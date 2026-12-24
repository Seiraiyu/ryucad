"""What openpyxl reads of each BOM workbook ryupdm writes (ryucad 50.D):
per sheet, its rows of (value, type), each row's outline level, the frozen
pane, and whether the header row is bold. Reads a manifest {"files": [...]}
and prints a JSON list, one entry per file."""

import json
import sys

import openpyxl


def cell(c):
    v = c.value
    if v is None:
        return [None, "empty"]
    if isinstance(v, bool):
        return [str(v), "bool"]
    if isinstance(v, (int, float)):
        return [repr(v) if isinstance(v, float) else str(v), "number"]
    return [str(v), "text"]


def sheet(ws):
    rows = []
    levels = []
    for r in ws.iter_rows():
        rows.append([cell(c) for c in r])
        levels.append(ws.row_dimensions[r[0].row].outline_level or 0)
    return {
        "name": ws.title,
        "rows": rows,
        "levels": levels,
        "freeze": ws.freeze_panes,
        "bold_header": all(c.font.b for c in ws[1] if c.value is not None),
        "formats": [c.number_format for r in ws.iter_rows(min_row=2) for c in r if isinstance(c.value, (int, float))],
    }


def main():
    files = json.load(open(sys.argv[1]))["files"]
    out = []
    for f in files:
        wb = openpyxl.load_workbook(f)
        out.append({"file": f, "sheets": [sheet(ws) for ws in wb.worksheets]})
    json.dump(out, sys.stdout)


main()
