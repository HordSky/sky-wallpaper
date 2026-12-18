#!/usr/bin/env python3
"""Kiểm tra thư viện skin: cấu trúc, giới hạn, màu, phần tử, và index.json khớp skin.json.
Chạy: python3 scripts/validate.py   (thoát mã 1 nếu có lỗi)."""
import json, re, sys, pathlib

ROOT = pathlib.Path(__file__).resolve().parent.parent
ELEMENTS = {"rrect", "circle", "line", "text", "hand", "ticks"}
COLOR = re.compile(r"^#[0-9A-Fa-f]{6}([0-9A-Fa-f]{2})?$")
ID = re.compile(r"^[a-z0-9][a-z0-9-]{1,39}$")
MAX_ELEMENTS, MAX_SIDE, MAX_BYTES = 200, 2000, 64 * 1024
errors = []

def err(where, msg):
    errors.append(f"{where}: {msg}")

def check_skin(path, data):
    where = str(path.relative_to(ROOT))
    if data.get("schema") != 1:
        err(where, "schema phải là 1")
    sid = data.get("id", "")
    if not ID.match(sid):
        err(where, f"id không hợp lệ: {sid!r}")
    if path.parent.name != sid:
        err(where, f"tên thư mục ({path.parent.name}) khác id ({sid})")
    for k in ("name", "author", "license"):
        if not isinstance(data.get(k), str) or not data.get(k):
            err(where, f"thiếu trường {k}")
    w, h = data.get("w"), data.get("h")
    if not (isinstance(w, (int, float)) and isinstance(h, (int, float)) and 0 < w <= MAX_SIDE and 0 < h <= MAX_SIDE):
        err(where, f"kích thước w/h phải trong (0, {MAX_SIDE}]")
    els = data.get("elements", [])
    if not isinstance(els, list) or len(els) > MAX_ELEMENTS:
        err(where, f"elements phải là danh sách tối đa {MAX_ELEMENTS} phần tử")
        return
    for i, e in enumerate(els):
        t = e.get("t")
        if t not in ELEMENTS:
            err(where, f"phần tử #{i} có loại không hỗ trợ: {t!r}")
            continue
        for key, val in e.items():
            if key in ("fill", "stroke", "color") and val is not None and not COLOR.match(str(val)):
                err(where, f"phần tử #{i} màu sai: {val!r}")
    if path.stat().st_size > MAX_BYTES:
        err(where, f"file quá lớn (> {MAX_BYTES // 1024} KB)")

def main():
    skins_dir = ROOT / "skins"
    found = {}
    for p in sorted(skins_dir.glob("*/skin.json")):
        try:
            data = json.loads(p.read_text(encoding="utf-8"))
        except (json.JSONDecodeError, UnicodeDecodeError) as e:
            err(str(p.relative_to(ROOT)), f"JSON lỗi: {e}")
            continue
        check_skin(p, data)
        found[data.get("id")] = data
    try:
        index = json.loads((ROOT / "index.json").read_text(encoding="utf-8"))
    except Exception as e:
        err("index.json", f"không đọc được: {e}")
        index = {"skins": []}
    listed = {s.get("id"): s for s in index.get("skins", [])}
    for sid in found.keys() - listed.keys():
        err("index.json", f"thiếu skin {sid!r}")
    for sid in listed.keys() - found.keys():
        err("index.json", f"liệt kê {sid!r} nhưng không có skins/{sid}/skin.json")
    for sid in found.keys() & listed.keys():
        s, d = listed[sid], found[sid]
        for k in ("name", "w", "h", "tags"):
            if s.get(k) != d.get(k):
                err("index.json", f"{sid}: trường {k} khác skin.json")
    if errors:
        print("\n".join(errors))
        print(f"\nCó {len(errors)} lỗi.")
        return 1
    print(f"OK: {len(found)} skin hợp lệ.")
    return 0

if __name__ == "__main__":
    sys.exit(main())
