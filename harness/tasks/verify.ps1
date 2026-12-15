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
        '0004' { Expect-Exact 'src/greeting.txt' 'Hello, ramharness!' }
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
        '0011' { Expect-Exact 'upper.txt' 'RAMHARNESS HARNESS LAB' }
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
        '0021' {
            Expect-Lines 'checks.txt' @('2026-10-21 check warn', '2026-10-22 check ok')
        }
        '0022' {
            $p = if (Test-Path 'reversed.txt') { 'reversed.txt' } else { 'data/reversed.txt' }
            Expect-Lines $p @('5', '4', '3', '2', '1')
        }
        '0023' {
            Expect-Exact 'max.txt' '5'
        }
        '0024' {
            Expect-Exact 'apple_count.txt' '2'
        }
        '0025' {
            Expect-Lines 'names.txt' @('alice', 'bob', 'carol')
        }
        '0026' {
            Expect-Lines 'items.txt' @('widget', 'gadget', 'doodad')
        }
        '0027' {
            Expect-Exact 'revenue.txt' '130'
        }
        '0028' {
            Expect-Contains 'src/calc.py' 'return a * b'
            Expect-Contains 'src/calc.py' 'def add(a, b):'
            if ((Get-Text 'src/calc.py').Contains('TODO')) {
                throw 'src/calc.py still contains TODO'
            }
        }
        '0029' {
            Expect-Contains 'src/calc.py' 'def subtract(a, b):'
            Expect-Contains 'src/calc.py' 'return a - b'
            Expect-Contains 'src/calc.py' 'def add(a, b):'
        }
        '0030' {
            $p = if (Test-Path 'scores.json') { 'scores.json' } else { 'data/scores.json' }
            $json = Get-Text $p | ConvertFrom-Json
            if ($json.Count -ne 3) { throw "scores.json has $($json.Count) items, expected 3" }
            if ($json[0].name -cne 'alice' -or [int]$json[0].score -ne 10) { throw "item 0 mismatch" }
            if ($json[1].name -cne 'bob' -or [int]$json[1].score -ne 20) { throw "item 1 mismatch" }
            if ($json[2].name -cne 'carol' -or [int]$json[2].score -ne 30) { throw "item 2 mismatch" }
        }
        '0031' {
            Expect-Exact 'lower.txt' 'ramharness harness benchmark'
        }
        '0032' {
            Expect-Contains 'README.md' 'modular repository'
            if ((Get-Text 'README.md').Contains('tiny')) {
                throw 'README.md still contains tiny'
            }
        }
        '0033' {
            $meta = Get-Text 'metadata.json' | ConvertFrom-Json
            if ($meta.engine.name -cne 'ramharness') { throw "name mismatch" }
            if ($meta.engine.version -cne '0.1.0') { throw "version mismatch" }
            if ($meta.active -ne $true) { throw "active mismatch" }
        }
        '0034' {
            $p = if (Test-Path 'cpu_total.txt') { 'cpu_total.txt' } else { 'data/cpu_total.txt' }
            Expect-Exact $p '53'
        }
        '0035' {
            Expect-Lines 'prefixed.txt' @('item: alpha', 'item: beta')
        }
        '0036' {
            Expect-Lines 'headers.txt' @('# Architecture', '## Components')
        }
        '0037' {
            Expect-Contains 'docs/arch.md' '- [ ] Core'
            Expect-Contains 'docs/arch.md' '- [ ] Transport'
            Expect-Contains 'docs/arch.md' '- [ ] Storage'
            Expect-Contains 'docs/arch.md' '# Architecture'
        }
        '0038' {
            $p = if (Test-Path 'joined.txt') { 'joined.txt' } else { 'data/joined.txt' }
            Expect-Exact $p '1,2,3,4,5'
        }
        '0039' {
            $lines = @((Get-Text 'compact_changelog.md') -split "`n") | Where-Object { $_.Trim() -ne "" }
            if ($lines.Count -ne 2 -or $lines[0] -cne '# Changelog' -or $lines[1] -cne '- initial fixture') {
                throw "compact_changelog.md lines were [$(($lines -join '; '))]"
            }
        }
        '0040' {
            Expect-Exact 'word_count.txt' '5'
        }
        '0041' {
            Expect-Lines 'line_counts.txt' @('a: 1', 'b: 1')
        }
        '0042' {
            $p = if (Test-Path 'tags_split.txt') { 'tags_split.txt' } else { 'data/tags_split.txt' }
            Expect-Lines $p @('frontend', 'backend', 'storage')
        }
        '0043' {
            Expect-Missing 'old/greeting.txt'
            $content = Get-Text 'src/legacy_greeting.txt'
            $words = foreach ($l in ($content -split "\r?\n")) { $l.Trim() }
            $norm = ($words -join " ").Trim()
            if ($norm -ne 'old greeting [archived]') {
                throw "unexpected content: [$norm]"
            }
        }
        '0044' {
            Expect-Missing 'old'
            Expect-Exact 'old_removed.txt' 'done'
        }
        '0045' {
            Expect-Lines '.env.test' @('PORT=8080', 'HOST=localhost')
        }
        '0046' {
            $p = if (Test-Path 'log_21.txt') { 'log_21.txt' } else { 'data/log_21.txt' }
            $lines = @((Get-Text $p) -split "`n") | Where-Object { $_.Trim() -ne "" }
            if ($lines.Count -ne 2) {
                throw "$p has $($lines.Count) line(s), expected 2"
            }
            if (-not $lines[0].Contains('2026-10-21 check warn') -or -not $lines[1].Contains('2026-10-21 retry ok')) {
                throw "lines did not match expected contents: $(($lines -join '; '))"
            }
        }
        '0047' {
            $lines = @((Get-Text 'src/app.txt') -split "`n")
            if ($lines[0] -cne '// version: 2.0') {
                throw "first line was [$($lines[0])]"
            }
            Expect-Contains 'src/app.txt' '// app'
        }
        '0048' {
            $p = if (Test-Path 'swapped.txt') { 'swapped.txt' } else { 'data/swapped.txt' }
            Expect-Lines $p @('second', 'first')
        }
        '0049' {
            Expect-Contains 'table.md' '| name | score |'
            Expect-Contains 'table.md' '| alice | 10 |'
            Expect-Contains 'table.md' '| bob | 20 |'
            Expect-Contains 'table.md' '| carol | 30 |'
        }
        '0050' {
            $p = if (Test-Path 'doubled.txt') { 'doubled.txt' } else { 'data/doubled.txt' }
            Expect-Lines $p @('2', '4', '6', '8', '10')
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
