#!/usr/bin/env python3
"""Extracts phase6-ux.md's §4.2 and §4.4 copy (P6.4) and §7's landing rows (P6.5) into
register_copy.json, for tests/copy.rs.

dev-design owns the copy; this keeps the test's expected strings the document's own rather than
restated by hand. Rerun it whenever §4.2, §4.4 or §7 changes, then run the web tests.

Usage: extract_register_copy.py <phase6-ux.md> <register_copy.json>
"""
import json
import re
import sys


def main():
    src, out = sys.argv[1:]
    text = open(src, encoding="utf-8").read()
    table = text[text.index("### 4.2"):text.index("### 4.3")]
    codes = {}
    for line in table.splitlines():
        m = re.match(r"^\| `([a-z_]+)` \| (\d{3}) \| .+? \| `([^`]+)`", line)
        if m:
            code, status, copy = m.groups()
            # The wait is filled by the web; the document's absent-wait form is "in a moment".
            codes[code] = {"status": int(status), "copy": copy.replace("{N} seconds", "a moment")}
    web = text[text.index("### 4.4"):text.index("## 5.")]
    rows = [re.search(r"\| (\d{3}) \| `([^`]+)`", l) for l in web.splitlines()]
    reach, unexpected = [m.groups() for m in rows if m]
    timeout = re.search(r"instead: `([^`]+)`", web).group(1)
    copy = text[text.index("## 7."):text.index("## 8.")]
    landing = {}
    for line in copy.splitlines():
        m = re.match(r"^\| Landing, (paragraph \d|`<h2>`) \| `([^`]+)` \|$", line)
        if m:
            landing[m.group(1).strip("`<>")] = m.group(2)
    if len(landing) != 5:
        sys.exit("expected 4 paragraphs and the h2 in §7's landing rows, found %d" % len(landing))
    if len(codes) != 11:
        sys.exit("expected 11 codes in §4.2, found %d" % len(codes))
    doc = {"source": "phase6-ux.md §4.2 and §4.4 (P6.4) and §7's landing rows (P6.5) (dev-design), extracted mechanically for the copy test",
           "codes": codes,
           "landing": landing,
           "web": {"unreachable": reach[1], "no_answer": timeout, "unexpected": unexpected[1]},
           "web_status": [int(reach[0]), int(unexpected[0])]}
    with open(out, "w", encoding="utf-8") as f:
        json.dump(doc, f, ensure_ascii=False, indent=2, sort_keys=True)
        f.write("\n")


if __name__ == "__main__":
    main()
