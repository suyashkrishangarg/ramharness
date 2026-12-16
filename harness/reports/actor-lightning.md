# Harness Lab report

Model: `nvidia/nemotron-3.5-lightning-30b-a3b`. Codex sandbox: danger-full-access. Runs: 50 (45 passed).

## By harness

| Harness | Tasks | Passed | Pass rate | Median | Total tokens | Cost USD |
| --- | --- | --- | --- | --- | --- | --- |
| ramharness | 50 | 45 | 90% | 98.6s | 629236 | 0.0000 |

## Runs

| Task | Title | Harness | Pass | Duration | Input | Output | Cost USD | Verification |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0001 | Create a text file | ramharness | yes | 7.08s | 6435 | 358 | 0.0000 | pass |
| 0002 | Create a nested markdown file | ramharness | yes | 41.74s | 6678 | 518 | 0.0000 | pass |
| 0003 | Append to a changelog | ramharness | yes | 100.83s | 11409 | 386 | 0.0000 | pass |
| 0004 | Edit a file in place | ramharness | yes | 114.03s | 8941 | 270 | 0.0000 | pass |
| 0005 | Replace a TODO line | ramharness | yes | 7.28s | 9020 | 498 | 0.0000 | pass |
| 0006 | Sum numbers from a file | ramharness | yes | 24.19s | 11954 | 560 | 0.0000 | pass |
| 0007 | Sum a CSV column | ramharness | yes | 79.30s | 14582 | 839 | 0.0000 | pass |
| 0008 | Write a JSON config | ramharness | yes | 87.52s | 11609 | 678 | 0.0000 | pass |
| 0009 | Sort lines | ramharness | yes | 177.62s | 17727 | 1302 | 0.0000 | pass |
| 0010 | Remove duplicate lines | ramharness | no | 180.58s | 0 | 0 | 0.0000 | fail |
| 0011 | Uppercase text | ramharness | yes | 9.56s | 6533 | 510 | 0.0000 | pass |
| 0012 | Count lines | ramharness | yes | 44.54s | 9168 | 296 | 0.0000 | pass |
| 0013 | Extract the first line | ramharness | yes | 93.97s | 11929 | 698 | 0.0000 | pass |
| 0014 | Concatenate two files | ramharness | yes | 92.20s | 15213 | 988 | 0.0000 | pass |
| 0015 | Move a file | ramharness | yes | 161.22s | 24107 | 883 | 0.0000 | pass |
| 0016 | Delete and create | ramharness | yes | 87.01s | 11047 | 373 | 0.0000 | pass |
| 0017 | Create a directory tree | ramharness | yes | 52.80s | 7196 | 1520 | 0.0000 | pass |
| 0018 | Write a markdown report | ramharness | yes | 41.72s | 6576 | 1358 | 0.0000 | pass |
| 0019 | Append the last line | ramharness | yes | 99.83s | 11675 | 668 | 0.0000 | pass |
| 0020 | Copy a file | ramharness | yes | 112.56s | 11105 | 464 | 0.0000 | pass |
| 0021 | Filter lines by keyword | ramharness | yes | 74.03s | 9403 | 661 | 0.0000 | pass |
| 0022 | Reverse lines | ramharness | yes | 152.43s | 23958 | 1307 | 0.0000 | pass |
| 0023 | Find maximum number | ramharness | yes | 176.62s | 17129 | 620 | 0.0000 | pass |
| 0024 | Count word occurrences | ramharness | yes | 78.25s | 12100 | 622 | 0.0000 | pass |
| 0025 | Extract CSV column | ramharness | yes | 139.34s | 14722 | 973 | 0.0000 | pass |
| 0026 | Extract JSON field | ramharness | yes | 59.63s | 11932 | 552 | 0.0000 | pass |
| 0027 | Calculate revenue from JSON | ramharness | yes | 116.06s | 12097 | 623 | 0.0000 | pass |
| 0028 | Implement Python function | ramharness | yes | 164.24s | 9176 | 309 | 0.0000 | pass |
| 0029 | Append Python function | ramharness | yes | 98.58s | 9231 | 337 | 0.0000 | pass |
| 0030 | Convert CSV to JSON | ramharness | yes | 41.48s | 9218 | 821 | 0.0000 | pass |
| 0031 | Lowercase text | ramharness | yes | 85.55s | 6542 | 1075 | 0.0000 | pass |
| 0032 | Replace word across file | ramharness | yes | 87.51s | 9169 | 687 | 0.0000 | pass |
| 0033 | Create nested JSON | ramharness | yes | 79.13s | 14168 | 3265 | 0.0000 | pass |
| 0034 | Sum TSV column | ramharness | yes | 118.16s | 12196 | 631 | 0.0000 | pass |
| 0035 | Prefix lines | ramharness | no | 145.86s | 14707 | 521 | 0.0000 | fail |
| 0036 | Extract markdown headers | ramharness | yes | 170.62s | 20486 | 1269 | 0.0000 | pass |
| 0037 | Convert list to checklist | ramharness | yes | 9.94s | 9130 | 293 | 0.0000 | pass |
| 0038 | Join lines with delimiter | ramharness | yes | 86.69s | 20586 | 749 | 0.0000 | pass |
| 0039 | Remove blank lines | ramharness | no | 125.47s | 0 | 0 | 0.0000 | fail |
| 0040 | Count words in file | ramharness | yes | 139.76s | 14318 | 728 | 0.0000 | pass |
| 0041 | Multi-file line count summary | ramharness | no | 122.86s | 14633 | 796 | 0.0000 | fail |
| 0042 | Split delimited string to lines | ramharness | yes | 108.56s | 14074 | 522 | 0.0000 | pass |
| 0043 | Rename and modify file | ramharness | yes | 126.86s | 17407 | 982 | 0.0000 | pass |
| 0044 | Delete folder and confirm | ramharness | yes | 69.75s | 9167 | 997 | 0.0000 | pass |
| 0045 | Create env file | ramharness | yes | 146.97s | 12085 | 3576 | 0.0000 | pass |
| 0046 | Filter log by date | ramharness | yes | 74.64s | 12004 | 1676 | 0.0000 | pass |
| 0047 | Prepend line to file | ramharness | yes | 74.29s | 9049 | 412 | 0.0000 | pass |
| 0048 | Swap two lines | ramharness | no | 104.55s | 0 | 0 | 0.0000 | pass |
| 0049 | Markdown table from data | ramharness | yes | 128.45s | 17309 | 706 | 0.0000 | pass |
| 0050 | Transform numbers list | ramharness | yes | 139.79s | 20696 | 763 | 0.0000 | pass |

## Gateway translations

No gateway requests were recorded.

## Failures

- 0010 / ramharness: verification=false exit=Some(1) timed_out=true
- 0035 / ramharness: verification=false exit=Some(0) timed_out=false
- 0039 / ramharness: verification=false exit=Some(1) timed_out=false
- 0041 / ramharness: verification=false exit=Some(0) timed_out=false
- 0048 / ramharness: verification=true exit=Some(1) timed_out=false
