"""Check the default release executable for debug comparison features."""

import struct
import subprocess
import sys
from pathlib import Path


DEBUG_IMPORTS = (
    "OpenProcess", "ReadProcessMemory", "WriteProcessMemory", "CreateToolhelp32Snapshot",
    "VirtualQueryEx", "Process32FirstW", "Process32NextW", "Module32FirstW", "Module32NextW",
    "GetModuleHandleExW", "K32EnumProcessModules",
    "PrintWindow", "EnumWindows", "GetWindowThreadProcessId",
)
DEBUG_MARKERS = (
    "ffxiv_dx11", "debug-compare", "sync-ffxiv", "CAM_MGR_AOB",
    "HOUSING_MGR_AOB", "FRAMEWORK_AOB", "ENV_MGR_AOB", "WEATHER_MGR_AOB",
    "GRAPHICS_CONFIG_AOB", "GAME_MAIN_AOB", "--ref-image", "DEBUG-ONLY A/B COMPARE",
    "PrintWindow(PW_RENDERFULLCONTENT)",
)


def imported_names(data):
    def read(fmt, offset):
        return struct.unpack_from("<" + fmt, data, offset)

    if data[:2] != b"MZ":
        raise ValueError("Missing DOS header")
    pe, = read("I", 0x3C)
    if data[pe:pe + 4] != b"PE\0\0":
        raise ValueError("Missing PE signature")
    sections, = read("H", pe + 6)
    optional_size, = read("H", pe + 20)
    opt = pe + 24
    magic, = read("H", opt)
    if magic == 0x20B:
        ptr, dir_offset = "Q", 112
        image_base, = read("Q", opt + 24)
    elif magic == 0x10B:
        ptr, dir_offset = "I", 96
        image_base, = read("I", opt + 28)
    else:
        raise ValueError(f"Unexpected optional header {magic:#x}")
    count, = read("I", opt + dir_offset - 4)
    if dir_offset + 8 * count > optional_size:
        raise ValueError("Data directories exceed optional header")

    ranges = []
    for index in range(sections):
        va, raw_size, raw_offset = read("III", opt + optional_size + 40 * index + 12)
        if raw_offset + raw_size > len(data):
            raise ValueError("Section exceeds file")
        ranges.append((va, raw_size, raw_offset))

    def offset(rva):
        for va, size, raw in ranges:
            if va <= rva < va + size:
                return raw + rva - va
        raise ValueError(f"Unmapped import RVA {rva:#x}")

    width = struct.calcsize("<" + ptr)
    ordinal = 1 << (8 * width - 1)
    names = set()
    for index, stride in ((1, 20), (13, 32)):  # Import and delay-import descriptors
        if count <= index:
            continue
        rva, size = read("II", opt + dir_offset + 8 * index)
        if not rva and not size:
            continue
        for position in range(0, size - stride + 1, stride):
            fields = read("I" * (stride // 4), offset(rva + position))
            if not any(fields):
                break
            base = image_base if index == 13 and not fields[0] & 1 else 0
            table = fields[4] if index == 13 else (fields[0] or fields[4])
            cursor = table - base
            while True:
                name, = read(ptr, offset(cursor))
                if not name:
                    break
                if not name & ordinal:
                    start = offset(name - base + 2)  # skip the import hint
                    end = data.index(b"\0", start)
                    names.add(data[start:end].decode("ascii"))
                cursor += width
        else:
            raise ValueError("Unterminated import directory")
    return names


def pe_subsystem(data):
    def read(fmt, offset):
        return struct.unpack_from("<" + fmt, data, offset)

    if data[:2] != b"MZ":
        raise ValueError("Missing DOS header")
    pe, = read("I", 0x3C)
    if data[pe:pe + 4] != b"PE\0\0":
        raise ValueError("Missing PE signature")
    opt = pe + 24
    subsystem, = read("H", opt + 68)
    return subsystem


def main(exe):
    data = exe.read_bytes()
    subsystem = pe_subsystem(data)
    if subsystem != 2:
        raise ValueError(f"Expected IMAGE_SUBSYSTEM_WINDOWS_GUI (2), got {subsystem}")
    imports = imported_names(data)
    bad_imports = sorted(imports.intersection(DEBUG_IMPORTS))
    lower = data.lower()
    markers = [s for s in DEBUG_MARKERS if any(
        s.lower().encode(encoding) in lower for encoding in ("ascii", "utf-16le")
    )]
    help_text = subprocess.check_output(
        [str(exe), "--help"], stderr=subprocess.STDOUT, timeout=30
    ).lower()
    if b"--help" not in help_text or b"--benchmark" not in help_text:
        raise ValueError("Expected the renderer's normal help output")
    help_hits = [s for s in DEBUG_MARKERS if s.lower().encode() in help_text]
    for label, hits, total in (
        ("PE debug imports", bad_imports, len(DEBUG_IMPORTS)),
        ("PE debug strings (ASCII/UTF-16LE)", markers, len(DEBUG_MARKERS)),
        ("CLI debug help markers", help_hits, len(DEBUG_MARKERS)),
    ):
        print(f"{label}: {len(hits)}/{total}" + (" " + ", ".join(hits) if hits else ""))
    return bool(bad_imports or markers or help_hits)


if __name__ == "__main__":
    sys.exit(main(Path(sys.argv[1]).resolve()))
