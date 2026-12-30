#!/usr/bin/env python3
"""Recompress one zip member with zopfli raw deflate, keeping all other entries.

The default member is the TinyASR pack voice/en-ru-uk.tzf. The zip stays a
standard deflate archive (no new unpacker is needed); only the pack's compressed
bytes get smaller. Every entry is verified byte-for-byte after the rewrite.
"""
import argparse
import os
import struct
import sys
import zipfile
import zlib

DEFAULT_MEMBER = "voice/en-ru-uk.tzf"


def raw_deflate(data: bytes, iterations: int) -> bytes:
    try:
        import zopfli.zlib as zopfli_zlib
    except ImportError as error:
        raise SystemExit(
            "zopfli is required: python3 -m pip install zopfli"
        ) from error
    wrapped = zopfli_zlib.compress(data, numiterations=iterations)
    raw = wrapped[2:-4]
    if zlib.decompress(raw, -15) != data:
        raise SystemExit("zopfli raw deflate did not round-trip")
    return raw


def dos_datetime(date_time):
    year, month, day, hour, minute, second = date_time
    dos_date = ((year - 1980) << 9) | (month << 5) | day
    dos_time = (hour << 11) | (minute << 5) | (second // 2)
    return dos_time, dos_date


def read_entry_raw(zip_path: str, info: zipfile.ZipInfo) -> bytes:
    with open(zip_path, "rb") as f:
        f.seek(info.header_offset)
        header = f.read(30)
        if len(header) != 30 or header[:4] != b"PK\x03\x04":
            raise SystemExit(f"bad local header for {info.filename}")
        _, _, _, _, _, _, _, _, _, name_len, extra_len = struct.unpack(
            "<IHHHHHIIIHH", header
        )
        f.seek(info.header_offset + 30 + name_len + extra_len)
        data = f.read(info.compress_size)
    if len(data) != info.compress_size:
        raise SystemExit(f"short compressed data for {info.filename}")
    return data


def rebuild(src: str, dst: str, member: str, iterations: int) -> tuple[int, int]:
    with zipfile.ZipFile(src) as z:
        infos = z.infolist()
        names = [info.filename for info in infos]
        if member not in names:
            raise SystemExit(f"{src} has no member {member}")
        if any(name.endswith("fr-de.tzf") for name in names):
            raise SystemExit(f"{src} must not contain fr-de.tzf")
        if len(infos) > 0xFFFE:
            raise SystemExit("too many zip entries for a non-ZIP64 archive")
        entries = []
        before_member = after_member = None
        for info in infos:
            data = z.read(info)
            method = info.compress_type
            compressed = read_entry_raw(src, info)
            if info.filename == member:
                before_member = info.compress_size
                compressed = raw_deflate(data, iterations)
                method = zipfile.ZIP_DEFLATED
                after_member = len(compressed)
            entries.append((info, data, method, compressed))
    if after_member is None or before_member is None:
        raise SystemExit(f"{member} was not found")
    flags_mask = ~0x08  # clear data descriptor: we write sizes in the header
    with open(dst, "wb") as out:
        central = []
        for info, data, method, compressed in entries:
            name = info.filename.encode("utf-8")
            flags = info.flag_bits & flags_mask
            if any(byte >= 0x80 for byte in name):
                flags |= 0x800
            dos_time, dos_date = dos_datetime(info.date_time)
            offset = out.tell()
            out.write(
                struct.pack(
                    "<IHHHHHIIIHH",
                    0x04034B50,
                    20,
                    flags,
                    method,
                    dos_time,
                    dos_date,
                    info.CRC,
                    len(compressed),
                    info.file_size,
                    len(name),
                    0,
                )
            )
            out.write(name)
            out.write(compressed)
            central.append(
                (info, name, flags, method, dos_time, dos_date, len(compressed), offset)
            )
        central_start = out.tell()
        for info, name, flags, method, dos_time, dos_date, csize, offset in central:
            out.write(
                struct.pack(
                    "<IHHHHHHIIIHHHHHII",
                    0x02014B50,
                    (info.create_system << 8) | 20,
                    20,
                    flags,
                    method,
                    dos_time,
                    dos_date,
                    info.CRC,
                    csize,
                    info.file_size,
                    len(name),
                    0,
                    0,
                    0,
                    0,
                    info.external_attr,
                    offset,
                )
            )
            out.write(name)
        central_size = out.tell() - central_start
        out.write(
            struct.pack(
                "<IHHHHIIH",
                0x06054B50,
                0,
                0,
                len(entries),
                len(entries),
                central_size,
                central_start,
                0,
            )
        )
    with zipfile.ZipFile(src) as old, zipfile.ZipFile(dst) as new:
        if new.testzip() is not None:
            raise SystemExit("rewritten zip failed its CRC check")
        if [i.filename for i in old.infolist()] != [i.filename for i in new.infolist()]:
            raise SystemExit("rewritten zip changed the entry list")
        for info in old.infolist():
            if zlib.crc32(new.read(info.filename)) != info.CRC:
                raise SystemExit(f"{info.filename} changed content")
    return before_member, after_member


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("zip_path")
    parser.add_argument("--member", default=DEFAULT_MEMBER)
    parser.add_argument("--iterations", type=int, default=15)
    args = parser.parse_args()
    if args.iterations < 1:
        parser.error("--iterations must be positive")
    before_size = os.path.getsize(args.zip_path)
    temp = args.zip_path + ".zopfli.tmp"
    before_member, after_member = rebuild(
        args.zip_path, temp, args.member, args.iterations
    )
    os.replace(temp, args.zip_path)
    after_size = os.path.getsize(args.zip_path)
    print(
        f"{args.member}: {before_member} -> {after_member} bytes; "
        f"zip {before_size} -> {after_size} bytes (saved {before_size - after_size})"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
