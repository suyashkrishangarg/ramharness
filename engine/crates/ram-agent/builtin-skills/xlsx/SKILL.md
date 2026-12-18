---
name: xlsx
description: Create or read Excel spreadsheets (.xlsx), with formulas, number formats and several sheets. Use when the user asks for a spreadsheet, an Excel file, a .xlsx or a table to open in Excel, or gives a .xlsx to read or analyze.
---

# Excel spreadsheets

Two scripts come with this skill. They need Python 3 and nothing else.

- `make_xlsx.py SPEC.json OUT.xlsx` writes a workbook from a JSON spec.
- `read_xlsx.py IN.xlsx [--formulas]` prints each sheet as CSV.

Run the scripts where they are: the `Folder:` line above this text is this skill's folder.
For example: `python "<Folder>/make_xlsx.py" spec.json out.xlsx`.
Keep the spec and the output in the workspace. Do not copy the scripts.

## Making a workbook

1. Use formulas for anything computed, so the sheet stays live: `"=SUM(B2:B4)"`, not a number
   you worked out.
2. Write the spec:

```json
{
  "sheets": [
    {
      "name": "Budget",
      "header": true,
      "freeze": "A2",
      "widths": [24, 12, 12, 14],
      "formats": {"C": "#,##0.00", "D": "#,##0.00"},
      "rows": [
        ["Item", "Qty", "Price", "Total"],
        ["Paper", 4, 3.5, "=B2*C2"],
        ["Pens", 10, 1.2, "=B3*C3"],
        ["Total", null, null, "=SUM(D2:D3)"]
      ]
    }
  ]
}
```

3. Run `python make_xlsx.py spec.json out.xlsx`.
4. Check the result with `python read_xlsx.py out.xlsx --formulas`.

Cell and sheet rules:

- **Cells:**
  - numbers and `true`/`false` stay typed;
  - a string that starts with `=` is a formula;
  - `null` is an empty cell;
  - any other string is text. A date can be written as text `2026-12-19`, or as a formula
    `=DATE(2026,12,19)` with a `formats` entry such as `"yyyy-mm-dd"`.
- **`header`:** the first row is bold, filled and filtered.
- **`freeze`:** the first cell that scrolls (`A2` keeps row 1 in view).
- **`widths`:** column widths in characters.
- **`formats`:** number formats by column letter. Common ones are `0%`, `#,##0`, `#,##0.00`,
  `yyyy-mm-dd` and `"₹"#,##0.00`.
- **Calculation:** Excel and LibreOffice recalculate formulas when the file opens. `read_xlsx.py`
  shows formulas, not their results, for files this script made.
- **Sheet names:** up to 31 characters, without `[ ] : * ? / \`.

## Reading a workbook

`python read_xlsx.py in.xlsx` prints each sheet as `## Sheet name` followed by CSV rows of
values, using the results Excel saved. `--formulas` shows each formula as `=...` in place of its
value.
