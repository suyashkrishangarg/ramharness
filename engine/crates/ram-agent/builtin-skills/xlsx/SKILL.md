---
name: xlsx
description: Create or change Excel spreadsheets (.xlsx), with formulas, number formats and several sheets. Use when the user asks for a spreadsheet, an Excel file, a table to open in Excel, or a change to a .xlsx. To read one, use the `read` tool.
---

# Excel spreadsheets

`make_xlsx.py SPEC.json OUT.xlsx` writes a workbook from a JSON spec. It needs Python 3 and
nothing else. Run it where it is: the `Folder:` line above this text is this skill's folder.
For example: `python "<Folder>/make_xlsx.py" spec.json out.xlsx`.
Keep the spec and the output in the workspace. Do not copy the script.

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
4. Check the result with the `read` tool: it shows each formula.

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
- **Calculation:** Excel and LibreOffice recalculate formulas when the file opens. Until then
  `read` shows formulas, not their results, for files this script made.
- **Sheet names:** up to 31 characters, without `[ ] : * ? / \`.

## Changing a workbook

`make_xlsx.py` only makes new files. Change one with the Python package `openpyxl`
(`load_workbook`, change cells, `save`), which keeps the other sheets, formulas and formats. If it is
not installed, say so and offer to install it. `read` names the first cell of each row (`A7`): take
the rows of a formula from there, and leave the header row out.
