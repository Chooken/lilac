#!/usr/bin/env python3
"""Writes `lib/Standard/Unicode/tables.lilac` from the Unicode data in `ucd/`.

    python tools/unicode/gen_tables.py lib/Standard/Unicode/tables.lilac

Standard library only; the output depends on nothing but the data files,
so rerunning it on the same data writes the same bytes. Change this file
and rerun it rather than editing the output.

Each table is a two-stage lookup over every code point (`0..10FFFF`):

    value(cp) = STAGE2[STAGE1[cp >> SHIFT] << SHIFT | cp & MASK]

The values are cut into blocks of `2^SHIFT`, each distinct block is kept
once (`STAGE2`), and `STAGE1` holds a block number per block: one byte
when there are at most 256 distinct blocks, else two (little-endian).
A value is one byte or two (little-endian). `two_stage` tries every
`SHIFT` from 5 to 9 and keeps the smallest. Each stage is one `\\xHH`
string literal, a `=>` `@byte_buffer` constant read with `@load_u8`.

Normalization (UAX #15) adds three such tables (the canonical combining
class, the NFC quick check, and where a scalar's decomposition is) and
two lists: `DECOMPOSITIONS`, each a count byte then 3 bytes per scalar
(the full canonical decomposition, already recursive), and
`COMPOSITIONS`, sorted 9-byte rows `first second composite` of the
primary composites. Hangul syllables are algorithmic, in neither.

Display width adds one more: the columns a scalar takes in a terminal
when it starts a character (`width_values`).

Case mapping adds one more: the number of a code point's row in
`CASE_ROWS`, where every code point that maps alike shares a row
(`case_mapping`).
"""

import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
UCD = os.path.join(HERE, "ucd")
CODE_POINTS = 0x110000

# The grapheme property byte (docs/string-implementation.md, step 8).
# Bits 0-3: Grapheme_Cluster_Break.
BREAK_CLASSES = [
    "Other", "CR", "LF", "Control", "Extend", "ZWJ", "Regional_Indicator",
    "Prepend", "SpacingMark", "L", "V", "T", "LV", "LVT",
]
# Bit 4: Extended_Pictographic.
EXTENDED_PICTOGRAPHIC = 0x10
# Bits 5-6: Indic_Conjunct_Break.
CONJUNCT_CLASSES = {"None": 0, "Consonant": 1, "Linker": 2, "Extend": 3}
CONJUNCT_SHIFT = 5
# Bit 7: White_Space.
WHITE_SPACE = 0x80

# General_Category's short names, in the order of `Unicode.GeneralCategory`.
CATEGORIES = [
    "Lu", "Ll", "Lt", "Lm", "Lo", "Mn", "Mc", "Me", "Nd", "Nl", "No",
    "Pc", "Pd", "Ps", "Pe", "Pi", "Pf", "Po", "Sm", "Sc", "Sk", "So",
    "Zs", "Zl", "Zp", "Cc", "Cf", "Cs", "Co", "Cn",
]
# The bits of a character property beside its category.
CHARACTER_FLAGS = {"Alphabetic": 0x20, "Uppercase": 0x40, "Lowercase": 0x80}


def read_version():
    with open(os.path.join(UCD, "VERSION"), encoding="utf-8") as f:
        return f.read().strip()


def ranges(name):
    """Yields `(first, last, fields)` for each data line of a UCD file:
    the code point range and the `;`-separated fields after it."""
    with open(os.path.join(UCD, name), encoding="utf-8") as f:
        for line in f:
            line = line.split("#", 1)[0].strip()
            if not line:
                continue
            fields = [part.strip() for part in line.split(";")]
            points = fields[0].split("..")
            first = int(points[0], 16)
            last = int(points[-1], 16)
            yield first, last, fields[1:]


def grapheme_values():
    values = bytearray(CODE_POINTS)
    for first, last, fields in ranges("GraphemeBreakProperty.txt"):
        cls = BREAK_CLASSES.index(fields[0])
        for cp in range(first, last + 1):
            values[cp] = cls
    for first, last, fields in ranges("emoji-data.txt"):
        if fields[0] == "Extended_Pictographic":
            for cp in range(first, last + 1):
                values[cp] |= EXTENDED_PICTOGRAPHIC
    for first, last, fields in ranges("DerivedCoreProperties.txt"):
        if fields[0] == "InCB":
            conjunct = CONJUNCT_CLASSES[fields[1]] << CONJUNCT_SHIFT
            for cp in range(first, last + 1):
                values[cp] |= conjunct
    for first, last, fields in ranges("PropList.txt"):
        if fields[0] == "White_Space":
            for cp in range(first, last + 1):
                values[cp] |= WHITE_SPACE
    # The surrogates are no scalars: nothing looks them up.
    return bytes(values)


def width_values():
    """The columns each code point takes in a terminal when it starts a
    character, after `wcwidth`: 2 for East Asian Wide and Fullwidth and
    for Emoji_Presentation; 0 for nonspacing and enclosing marks, format
    characters and controls (U+00AD, the soft hyphen, stays 1, as
    terminals show it), and for the Hangul vowels and finals that join a
    leading consonant (U+1160..U+11FF, U+D7B0..U+D7FF); else 1, East
    Asian Ambiguous included."""
    values = bytearray([1]) * CODE_POINTS
    for first, last, fields in ranges("EastAsianWidth.txt"):
        if fields[0] in ("W", "F"):
            for cp in range(first, last + 1):
                values[cp] = 2
    for first, last, fields in ranges("emoji-data.txt"):
        if fields[0] == "Emoji_Presentation":
            for cp in range(first, last + 1):
                values[cp] = 2
    with open(os.path.join(UCD, "UnicodeData.txt"), encoding="utf-8") as f:
        for line in f:
            fields = line.split(";")
            if fields[2] in ("Mn", "Me", "Cf", "Cc"):
                values[int(fields[0], 16)] = 0
    for first, last in ((0x1160, 0x11FF), (0xD7B0, 0xD7FF)):
        for cp in range(first, last + 1):
            values[cp] = 0
    values[0xAD] = 1
    return bytes(values)


def character_values():
    """One byte per code point: the number of its General_Category in
    `CATEGORIES`, and the `CHARACTER_FLAGS` it has."""
    values = bytearray([CATEGORIES.index("Cn")]) * CODE_POINTS
    digits = {}
    first = None
    with open(os.path.join(UCD, "UnicodeData.txt"), encoding="utf-8") as f:
        for line in f:
            fields = line.split(";")
            cp = int(fields[0], 16)
            # A large block is its first and last code points.
            if fields[1].endswith("First>"):
                first = cp
                continue
            start = first if fields[1].endswith("Last>") else cp
            first = None
            for each in range(start, cp + 1):
                values[each] = CATEGORIES.index(fields[2])
            if fields[2] == "Nd":
                digits[cp] = int(fields[6])
    # `Unicode.digit_value` counts from the start of a run of digits.
    for cp, digit in digits.items():
        start = cp
        while start - 1 in digits:
            start -= 1
        assert (cp - start) % 10 == digit, hex(cp)
    for first, last, fields in ranges("DerivedCoreProperties.txt"):
        for cp in range(first, last + 1):
            values[cp] |= CHARACTER_FLAGS.get(fields[0], 0)
    return bytes(values)


def two_stage(values, width):
    """The smallest two-stage form of `values` (`width` bytes each):
    `(shift, entry_bytes, stage1, stage2)`."""
    best = None
    for shift in range(5, 10):
        size = (1 << shift) * width
        blocks = {}
        stage1 = []
        stage2 = bytearray()
        for start in range(0, len(values), size):
            block = values[start:start + size]
            if block not in blocks:
                blocks[block] = len(blocks)
                stage2 += block
            stage1.append(blocks[block])
        entry_bytes = 1 if len(blocks) <= 256 else 2
        encoded = bytearray()
        for number in stage1:
            encoded += number.to_bytes(entry_bytes, "little")
        total = len(encoded) + len(stage2)
        if best is None or total < best[0]:
            best = (total, shift, entry_bytes, bytes(encoded), bytes(stage2))
    return best[1:]


def literal(data):
    return '"' + "".join(f"\\x{byte:02X}" for byte in data) + '"'


def lookup(name, doc, prefix, values, width=1):
    """The stage constants and the lookup function of one table, whose
    `values` are `width` bytes each (1 or 2)."""
    shift, entry_bytes, stage1, stage2 = two_stage(values, width)
    for cp in range(CODE_POINTS):
        block = int.from_bytes(stage1[(cp >> shift) * entry_bytes:][:entry_bytes], "little")
        at = ((block << shift) | (cp & ((1 << shift) - 1))) * width
        assert stage2[at:at + width] == values[cp * width:cp * width + width]
    mask = (1 << shift) - 1
    if entry_bytes == 1:
        block = (
            f"    block: @bit_native = @extend_zero(@load_u8(ref @byte_buffer_ptr({prefix}_STAGE1), entry))\n"
        )
    else:
        block = (
            f"    stage1: ref @bit8 = ref @byte_buffer_ptr({prefix}_STAGE1)\n"
            "    at: @bit_native = @i_mul_native(entry, 0x2)\n"
            "    low: @bit_native = @extend_zero(@load_u8(ref stage1, at))\n"
            "    high: @bit_native = @extend_zero(@load_u8(ref stage1, @i_add_native(at, 0x1)))\n"
            "    block: @bit_native = @bit_or_native(low, @bit_shift_left_native(high, 0x8))\n"
        )
    if width == 1:
        out = "property: @bit8"
        read = f"    property = @load_u8(ref @byte_buffer_ptr({prefix}_STAGE2), offset)\n"
        unit = "property bytes"
    else:
        out = "property: @bit32"
        read = (
            f"    stage2: ref @bit8 = ref @byte_buffer_ptr({prefix}_STAGE2)\n"
            "    at: @bit_native = @i_mul_native(offset, 0x2)\n"
            "    low: @bit32 = @extend_zero(@load_u8(ref stage2, at))\n"
            "    high: @bit32 = @extend_zero(@load_u8(ref stage2, @i_add_native(at, 0x1)))\n"
            "    property = @bit_or_32(low, @bit_shift_left_32(high, 0x8))\n"
        )
        unit = "two-byte properties"
    return f"""
/// {doc}
/// {len(stage1) + len(stage2)} bytes: {len(stage1) // entry_bytes} blocks of {1 << shift} code points,
/// {len(stage2) // width >> shift} of them distinct.
{name}: function (value: @bit32) {out} {{
    entry: @bit_native = @extend_zero(@bit_shift_right_u_32(value, 0x{shift:X}))
{block}    within: @bit_native = @extend_zero(@bit_and_32(value, 0x{mask:X}))
    offset: @bit_native = @bit_or_native(@bit_shift_left_native(block, 0x{shift:X}), within)
{read}}}

/// The blocks of `{name}`, each a block number.
{prefix}_STAGE1: @byte_buffer => {literal(stage1)}

/// The distinct blocks of `{name}`, each {1 << shift} {unit}.
{prefix}_STAGE2: @byte_buffer => {literal(stage2)}
"""


def unicode_data():
    """`(classes, decompositions)` from UnicodeData.txt: each code
    point's nonzero canonical combining class, and each canonical
    decomposition (one level; compatibility ones are left out)."""
    classes = {}
    decompositions = {}
    with open(os.path.join(UCD, "UnicodeData.txt"), encoding="utf-8") as f:
        for line in f:
            fields = line.split(";")
            cp = int(fields[0], 16)
            if int(fields[3]):
                classes[cp] = int(fields[3])
            if fields[5] and not fields[5].startswith("<"):
                decompositions[cp] = [int(part, 16) for part in fields[5].split()]
    return classes, decompositions


def full_decomposition(cp, decompositions):
    if cp not in decompositions:
        return [cp]
    parts = []
    for part in decompositions[cp]:
        parts += full_decomposition(part, decompositions)
    return parts


def normalization():
    """The normalization tables and lists, as Lilac text."""
    classes, decompositions = unicode_data()
    combining = bytearray(CODE_POINTS)
    for cp, value in classes.items():
        combining[cp] = value

    quick = bytearray(CODE_POINTS)
    excluded = set()
    for first, last, fields in ranges("DerivedNormalizationProps.txt"):
        if fields[0] == "NFC_QC":
            value = {"M": 1, "N": 2}[fields[1]]
            for cp in range(first, last + 1):
                quick[cp] = value
        elif fields[0] == "Full_Composition_Exclusion":
            excluded.update(range(first, last + 1))

    # Each decomposition once, in code point order. A table entry is 1
    # plus its offset, so 0 is none.
    places = bytearray(CODE_POINTS * 2)
    listed = bytearray()
    for cp in sorted(decompositions):
        parts = full_decomposition(cp, decompositions)
        assert 1 <= len(parts) <= 4, hex(cp)
        # A decomposition starting with a mark is all marks: `Nfd` takes
        # a scalar into the run before it by its first part alone.
        assert classes.get(parts[0], 0) == 0 or all(classes.get(part, 0) for part in parts), hex(cp)
        entry = len(listed) + 1
        assert entry < 0x10000
        places[cp * 2:cp * 2 + 2] = entry.to_bytes(2, "little")
        listed.append(len(parts))
        for part in parts:
            listed += part.to_bytes(3, "little")

    # A primary composite: a canonical decomposition of two that no
    # exclusion takes out (singletons and mark-first ones all are).
    rows = []
    for cp, parts in decompositions.items():
        if cp in excluded:
            continue
        assert len(parts) == 2, hex(cp)
        rows.append(((parts[0] << 21) | parts[1], parts[0], parts[1], cp))
    rows.sort()
    pairs = bytearray()
    for _key, first, second, cp in rows:
        pairs += first.to_bytes(3, "little") + second.to_bytes(3, "little") + cp.to_bytes(3, "little")

    text = lookup(
        "combining_class",
        "The canonical combining class of code point `value` (at most\n"
        "/// U+10FFFF): 0 for a starter.",
        "COMBINING",
        bytes(combining),
    )
    text += lookup(
        "nfc_quick_check",
        "The NFC_Quick_Check of code point `value` (at most U+10FFFF):\n"
        "/// 0 Yes, 1 Maybe, 2 No.",
        "NFC_QUICK",
        bytes(quick),
    )
    text += lookup(
        "decomposition_entry",
        "Where the full canonical decomposition of code point `value` (at\n"
        "/// most U+10FFFF) is: 1 plus its offset in `DECOMPOSITIONS`, or 0\n"
        "/// when it has none (a Hangul syllable has none here).",
        "DECOMPOSITION",
        bytes(places),
        width=2,
    )
    text += f"""
/// The full canonical decompositions, {len(decompositions)} of them: each a count
/// byte, then 3 bytes (little-endian) per scalar.
DECOMPOSITIONS: @byte_buffer => {literal(listed)}

/// How many rows `COMPOSITIONS` has.
COMPOSITION_COUNT: Int => {len(rows)}

/// The primary composites, rows of 9 bytes: the first scalar, the
/// second and their composite, 3 bytes each (little-endian), sorted by
/// the first, then the second.
COMPOSITIONS: @byte_buffer => {literal(pairs)}
"""
    return text


def case_mapping():
    """The case table and lists, as Lilac text. A row of `CASE_ROWS` is
    16 bytes, little-endian: the flags (1 Cased, 2 Case_Ignorable); what
    to add, modulo 2^24, for the simple uppercase, the simple lowercase
    and the folding (3 bytes each); and for the full uppercase, the full
    lowercase and the full folding, 1 plus the offset in `CASE_LISTS` of
    what it becomes, or 0 when the sum above is it (2 bytes each)."""
    simple = [{}, {}]
    with open(os.path.join(UCD, "UnicodeData.txt"), encoding="utf-8") as f:
        for line in f:
            fields = line.strip("\n").split(";")
            for mapping, field in zip(simple, fields[12:14]):
                if field:
                    mapping[int(fields[0], 16)] = int(field, 16)
    # Upper, lower, fold: the mappings to more than the simple one.
    full = [{}, {}, {}]
    for cp, _last, fields in ranges("SpecialCasing.txt"):
        lower, _title, upper, condition = fields[:4]
        if condition:
            # A language's rules, or the final sigma, which is code.
            assert condition == "Final_Sigma" or condition[:2] in ("lt", "tr", "az"), condition
            continue
        for mapping, plain, field in ((full[0], simple[0], upper), (full[1], simple[1], lower)):
            parts = [int(part, 16) for part in field.split()]
            if parts != [plain.get(cp, cp)]:
                mapping[cp] = parts
    fold = {}
    for cp, _last, fields in ranges("CaseFolding.txt"):
        parts = [int(part, 16) for part in fields[1].split()]
        if fields[0] == "C":
            fold[cp] = parts[0]
        elif fields[0] == "F":
            full[2][cp] = parts

    flags = bytearray(CODE_POINTS)
    for first, last, fields in ranges("DerivedCoreProperties.txt"):
        flag = {"Cased": 1, "Case_Ignorable": 2}.get(fields[0], 0)
        if flag:
            for cp in range(first, last + 1):
                flags[cp] |= flag

    listed = bytearray()
    offsets = {}
    rows = {bytes(16): 0}
    values = bytearray(CODE_POINTS * 2)
    for cp in range(CODE_POINTS):
        row = bytearray([flags[cp]])
        for mapping in (simple[0], simple[1], fold):
            row += ((mapping.get(cp, cp) - cp) % (1 << 24)).to_bytes(3, "little")
        for mapping in full:
            entry = 0
            if cp in mapping:
                parts = mapping[cp]
                assert 1 <= len(parts) <= 3, hex(cp)
                data = bytes([len(parts)]) + b"".join(part.to_bytes(3, "little") for part in parts)
                if data not in offsets:
                    offsets[data] = len(listed) + 1
                    listed += data
                entry = offsets[data]
            row += entry.to_bytes(2, "little")
        number = rows.setdefault(bytes(row), len(rows))
        values[cp * 2:cp * 2 + 2] = number.to_bytes(2, "little")

    text = lookup(
        "case_row",
        "The number of code point `value`'s row in `CASE_ROWS` (`value` at\n"
        "/// most U+10FFFF): 0 for one that case does nothing to.",
        "CASE",
        bytes(values),
        width=2,
    )
    text += f"""
/// How case changes a code point, {len(rows)} rows of 16 bytes
/// (`case_mapping` in the generator has the layout).
CASE_ROWS: @byte_buffer => {literal(b"".join(rows))}

/// What a code point becomes when that is not one sum away: each a
/// count byte, then 3 bytes (little-endian) per scalar.
CASE_LISTS: @byte_buffer => {literal(listed)}
"""
    return text


def main():
    if len(sys.argv) != 2:
        sys.exit("usage: gen_tables.py <output .lilac file>")
    version = read_version()
    body = lookup(
        "grapheme_property",
        "The grapheme property byte of code point `value` (at most\n"
        "/// U+10FFFF): bits 0-3 its Grapheme_Cluster_Break (0 Other, 1 CR,\n"
        "/// 2 LF, 3 Control, 4 Extend, 5 ZWJ, 6 Regional_Indicator, 7 Prepend,\n"
        "/// 8 SpacingMark, 9 L, 10 V, 11 T, 12 LV, 13 LVT), bit 4\n"
        "/// Extended_Pictographic, bits 5-6 its Indic_Conjunct_Break (0 None,\n"
        "/// 1 Consonant, 2 Linker, 3 Extend), bit 7 White_Space.",
        "GRAPHEME",
        grapheme_values(),
    )
    body += normalization()
    body += lookup(
        "display_width",
        "The columns code point `value` (at most U+10FFFF) takes in a\n"
        "/// terminal when it starts a character: 0, 1 or 2 (`width_values`\n"
        "/// in the generator has the rules).",
        "WIDTH",
        width_values(),
    )
    body += case_mapping()
    body += lookup(
        "character_property",
        "What kind of character code point `value` (at most U+10FFFF) is:\n"
        "/// bits 0-4 its General_Category, as `GeneralCategory` numbers them,\n"
        "/// bit 5 Alphabetic, bit 6 Uppercase, bit 7 Lowercase.",
        "CHARACTER",
        character_values(),
    )
    text = (
        "// Generated by tools/unicode/gen_tables.py from the Unicode "
        f"{version} data in\n"
        "// tools/unicode/ucd: edit that and rerun it.\n"
        "//\n"
        "// Each table is a two-stage lookup: the code point's block picks a\n"
        "// distinct block of values, and its low bits the value in it.\n"
        "\n"
        "private {\n"
        + "\n".join(
            ("    " + line if line else line) for line in body.strip("\n").split("\n")
        )
        + "\n}\n"
    )
    with open(sys.argv[1], "w", encoding="utf-8", newline="\n") as f:
        f.write(text)


if __name__ == "__main__":
    main()
