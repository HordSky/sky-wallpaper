#!/usr/bin/env python3
"""Đổi sps/vps_max_dec_pic_buffering_minus1 từ 2 xuống 1 (cùng 3 bit) trong luồng Annex-B HEVC của x265."""
import sys, re

def unescape(b):
    out = bytearray(); i = 0; z = 0
    while i < len(b):
        if z >= 2 and b[i] == 3:
            z = 0; i += 1; continue
        out.append(b[i]); z = z + 1 if b[i] == 0 else 0; i += 1
    return bytes(out)

def escape(b):
    out = bytearray(); z = 0
    for x in b:
        if z >= 2 and x <= 3:
            out.append(3); z = 0
        out.append(x); z = z + 1 if x == 0 else 0
    return bytes(out)

class Bits:
    def __init__(s, d): s.d = d; s.p = 0
    def u(s, n):
        v = 0
        for _ in range(n):
            v = (v << 1) | ((s.d[s.p >> 3] >> (7 - (s.p & 7))) & 1); s.p += 1
        return v
    def ue(s):
        z = 0
        while s.u(1) == 0: z += 1
        return (1 << z) - 1 + (s.u(z) if z else 0)

def set_bits(d, pos, nbits, val):
    d = bytearray(d)
    for i in range(nbits):
        bit = (val >> (nbits - 1 - i)) & 1
        bp = pos + i
        m = 1 << (7 - (bp & 7))
        d[bp >> 3] = (d[bp >> 3] & ~m) | (m if bit else 0)
    return bytes(d)

def patch(nal):
    t = (nal[0] >> 1) & 0x3F
    if t not in (32, 33): return nal, None
    hdr, body = nal[:2], unescape(nal[2:])
    r = Bits(body)
    if t == 32:
        r.u(4); r.u(2); r.u(6); sub = r.u(3); r.u(1); r.u(16)
    else:
        r.u(4); sub = r.u(3); r.u(1)
    r.p += 96                      # profile_tier_level (max_sub_layers_minus1 = 0)
    assert sub == 0, "chưa hỗ trợ sub-layer"
    if t == 33:
        r.ue(); cf = r.ue()
        if cf == 3: r.u(1)
        r.ue(); r.ue()
        if r.u(1):
            for _ in range(4): r.ue()
        r.ue(); r.ue(); r.ue()
    present = r.u(1)
    pos = r.p
    v = r.ue()
    end = r.p
    info = (t, present, v, end - pos)
    if v == 2 and end - pos == 3:
        body = set_bits(body, pos, 3, 0b010)
        return hdr + escape(body), info + ("đã đổi 2 -> 1",)
    return nal, info + ("giữ nguyên",)

data = open(sys.argv[1], 'rb').read()
starts = [m.start() for m in re.finditer(b'\x00\x00\x01', data)]
out = bytearray(); log = []
for i, s in enumerate(starts):
    e = starts[i + 1] if i + 1 < len(starts) else len(data)
    nal = data[s + 3:e]
    # bỏ byte 0 đệm của start code 4 byte ở cuối NAL trước
    trail = 0
    while nal and nal[-1] == 0 and i + 1 < len(starts):
        nal = nal[:-1]; trail += 1
    new, info = patch(nal)
    if info: log.append(info)
    out += b'\x00\x00\x00\x01' + new
open(sys.argv[2], 'wb').write(out)
for l in log: print("NAL", l)
