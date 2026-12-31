"""Gameplay v1 for the ordinary command and event socket."""
import math
import struct
from fields import FIELDS

IDS = {s: i for i, s in enumerate(FIELDS, 1)}


def encode(value):
    out = bytearray([5])

    def number(n):
        while n >= 128:
            out.append((n & 127) | 128)
            n >>= 7
        out.append(n)

    def string(s):
        raw = s.encode()
        number(len(raw))
        out.extend(raw)

    def write(v, depth=0):
        if depth > 64:
            raise ValueError("Packet nesting limit")
        if v is None:
            out.append(0)
        elif isinstance(v, bool):
            out.append(1 + v)
        elif isinstance(v, int):
            if not -(1 << 63) <= v < 1 << 64:
                raise OverflowError("Integer overflow")
            if 0 <= v < 247:
                out.append(v + 9)
            else:
                out.append(3 if v > 0 else 4)
                number(abs(v))
        elif isinstance(v, float) and math.isfinite(v):
            out.append(5)
            out.extend(struct.pack("<d", v))
        elif isinstance(v, str):
            out.append(6)
            string(v)
        elif isinstance(v, dict):
            out.append(7)
            number(len(v))
            for k, item in v.items():
                field = IDS.get(k, 0)
                number(field)
                if not field:
                    string(k)
                write(item, depth + 1)
        elif isinstance(v, list):
            out.append(8)
            number(len(v))
            for item in v:
                write(item, depth + 1)
        else:
            raise ValueError("Unsupported packet value")

    write(value)
    return bytes(out)


def decode(packet):
    pos = 0

    def take(n):
        nonlocal pos
        if n > len(packet) - pos:
            raise ValueError("Truncated packet")
        pos += n
        return packet[pos - n:pos]

    def number():
        n = 0
        for shift in range(0, 64, 7):
            b = take(1)[0]
            if (shift == 63 and b > 1) or (shift and b == 0):
                raise ValueError("Invalid integer")
            n |= (b & 127) << shift
            if b < 128:
                return n
        raise ValueError("Integer overflow")

    def string():
        return take(number()).decode()

    def read(depth=0):
        if depth > 64:
            raise ValueError("Packet nesting limit")
        tag = take(1)[0]
        if tag < 3:
            return (None, False, True)[tag]
        if tag in (3, 4):
            n = number()
            if tag == 3 and n >= 247:
                return n
            if tag == 4 and 0 < n <= 1 << 63:
                return -n
            raise ValueError("Invalid integer")
        if tag == 5:
            n, = struct.unpack("<d", take(8))
            if not math.isfinite(n):
                raise ValueError("Invalid float")
            return n
        if tag == 6:
            return string()
        if tag == 7:
            result = {}
            for _ in range(number()):
                field = number()
                if field > len(FIELDS):
                    raise ValueError("Unknown field")
                key = FIELDS[field - 1] if field else string()
                if key in result:
                    raise ValueError("Duplicate field")
                result[key] = read(depth + 1)
            return result
        if tag == 8:
            return [read(depth + 1) for _ in range(number())]
        return tag - 9

    if take(1) != bytes([5]):
        raise ValueError("Expected binary gameplay v1")
    result = read()
    if pos != len(packet):
        raise ValueError("Trailing packet bytes")
    return result
