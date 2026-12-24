//! Grapheme segmentation (string plan phase 3) and normalization (phase
//! 5) against Unicode's own conformance files in `tools/unicode/ucd`,
//! and case mapping against its data files.
//!
//! Graphemes: each row of the file is a run of scalars with `÷` (a boundary) or `×`
//! (none) between them. This test packs every row into one byte string:
//! each scalar's UTF-8, then `FF` for a boundary after it or `FE` for
//! none (the last scalar takes no mark: the end is a boundary), and `C0`
//! ending the row; none of the three bytes occurs in UTF-8. The program
//! builds each row's string and checks its boundaries four ways: the
//! character view forward and backward, `index_after` and `index_before`,
//! and `get_count`. It prints a line per failing row and runs in Debug
//! and in Release.
//!
//! Normalization: each row of `NormalizationTest.txt` is five columns of
//! scalars, c1 to c5, packed as UTF-8 with `FE` after each column and
//! `C0` ending the row. The program checks UAX #15's invariants for the
//! forms it has: c2 = NFC(c1) = NFC(c2) = NFC(c3), c4 = NFC(c4) =
//! NFC(c5), c3 = NFD(c1) = NFD(c2) = NFD(c3), c5 = NFD(c4) = NFD(c5);
//! that `is_normalized` agrees; and that c1, c2 and c3 are `==`, order
//! `.Equal` and hash alike, and c4 and c5 likewise. Every scalar Part 1
//! does not list is its own NFC and NFD; those go as ranges, 3 bytes per
//! end.
//!
//! Case: each scalar that `UnicodeData.txt`, `SpecialCasing.txt` or
//! `CaseFolding.txt` maps is a row of its own UTF-8, its simple lowercase
//! and uppercase, then its full lowercase, uppercase and folding, packed
//! as the normalization rows are. Every other scalar must map to itself.
//! `is_cased` and `is_case_ignorable` are checked for every scalar, from
//! ranges of 7 bytes: both ends and the two answers.
//!
//! Kinds: the `General_Category`, the Alphabetic, Uppercase and Lowercase
//! properties and the digit value of every scalar, from ranges of 9 bytes:
//! both ends, the category's number, the three answers as bits, and the
//! digit plus 1 (0 for none).
//!
//! Update the data with the Unicode release's files (`tools/unicode/ucd`),
//! then rerun `tools/unicode/gen_tables.py`.

mod support;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::process::Command;

const TEST_DATA: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tools/unicode/ucd/GraphemeBreakTest.txt"
));

/// Every row as bytes (see the module comment) and the row count.
fn packed_rows() -> (Vec<u8>, usize) {
    let mut bytes = Vec::new();
    let mut rows = 0;
    for line in TEST_DATA.lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        assert_eq!(
            parts.first(),
            Some(&"÷"),
            "a row starts with a boundary: {line}"
        );
        assert_eq!(
            parts.last(),
            Some(&"÷"),
            "a row ends with a boundary: {line}"
        );
        let inner = &parts[1..parts.len() - 1];
        for (index, part) in inner.iter().enumerate() {
            if index % 2 == 0 {
                let value = u32::from_str_radix(part, 16).expect("a code point");
                let scalar = char::from_u32(value).expect("the file holds scalars only");
                let mut utf8 = [0; 4];
                bytes.extend_from_slice(scalar.encode_utf8(&mut utf8).as_bytes());
            } else {
                bytes.push(match *part {
                    "÷" => 0xFF,
                    "×" => 0xFE,
                    other => panic!("unknown mark {other}"),
                });
            }
        }
        bytes.push(0xC0);
        rows += 1;
    }
    (bytes, rows)
}

fn program() -> (String, usize) {
    let (bytes, rows) = packed_rows();
    assert!(rows > 500, "only {rows} rows");
    let mut literal = String::new();
    for byte in bytes {
        let _ = write!(literal, "\\x{byte:02X}");
    }
    let source = format!(
        r#"using Standard
using Standard.Collections
using Standard.Io

DATA: @byte_buffer => "{literal}"

main: function () nothing {{
    data: UnsafeSlice[Byte] = DATA
    at: Int = 0
    row: Int = 0
    failed: Int = 0
    loop if at < data.get_count() {{
        text: String = String.new("")
        // The boundaries' byte offsets, the start and the end included.
        expected: List[Int] = List[Int].new()
        expected.add(0)
        start: Int = at
        loop if data.get(at) != 0xC0 as Byte {{
            byte: Byte = data.get(at)
            if byte == 0xFF as Byte or byte == 0xFE as Byte {{
                text.add_bytes_lossy(data.slice(Range.of(start, at)))
                if byte == 0xFF as Byte {{
                    expected.add(text.bytes().get_count())
                }}
                start = at + 1
            }}
            at += 1
        }}
        text.add_bytes_lossy(data.slice(Range.of(start, at)))
        expected.add(text.bytes().get_count())
        at += 1
        if not check(ref text, ref expected) {{
            print_line($"FAIL row {{row + 1}}")
            failed += 1
        }}
        row += 1
    }}
    print_line($"checked {{row}} rows, {{failed}} failed")
}}

/// Whether every way of segmenting `text` finds the `expected` offsets.
check: function (text: ref String, expected: ref List[Int]) ok: Bool {{
    ok = text.get_count() == expected.get_count() - 1
    // The character view, forward.
    offset: Int = 0
    index: Int = 1
    forward: StringCharacterView = text.characters()
    loop if forward.next() -> character: Character {{
        offset += character.bytes().get_count()
        if index >= expected.get_count() or expected.get(index) != offset {{
            ok = false
        }}
        index += 1
    }}
    ok = ok and index == expected.get_count()
    // The character view, backward.
    offset = text.bytes().get_count()
    index = expected.get_count() - 2
    backward: StringCharacterView = text.characters()
    loop if backward.next_back() -> character: Character {{
        offset -= character.bytes().get_count()
        if index < 0 or expected.get(index) != offset {{
            ok = false
        }}
        index -= 1
    }}
    ok = ok and index == -1 as Int
    // index_after and index_before.
    position: StringIndex = text.start_index()
    index = 1
    loop if position != text.end_index() and index < expected.get_count() {{
        next: StringIndex = text.index_after(position)
        if next.get_offset() != expected.get(index) or text.index_before(next) != position {{
            ok = false
        }}
        position = next
        index += 1
    }}
    ok = ok and position == text.end_index() and index == expected.get_count()
}}
"#
    );
    (source, rows)
}

const NORMALIZATION_DATA: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tools/unicode/ucd/NormalizationTest.txt"
));

/// The normalization rows packed (see the module comment), the row
/// count, and the ranges of scalars Part 1 does not list, as 3-byte
/// little-endian ends.
fn packed_normalization() -> (Vec<u8>, usize, Vec<u8>) {
    let mut bytes = Vec::new();
    let mut rows = 0;
    let mut listed = vec![false; 0x11_0000];
    let mut part = "";
    for line in NORMALIZATION_DATA.lines() {
        if let Some(name) = line.strip_prefix('@') {
            part = name.split_whitespace().next().unwrap_or("");
            continue;
        }
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let columns: Vec<&str> = line.split(';').collect();
        assert_eq!(columns.len(), 6, "five columns and a final `;`: {line}");
        for (index, column) in columns[..5].iter().enumerate() {
            for value in column.split_whitespace() {
                let value = u32::from_str_radix(value, 16).expect("a code point");
                let scalar = char::from_u32(value).expect("the file holds scalars only");
                if part == "Part1" && index == 0 {
                    listed[value as usize] = true;
                }
                let mut utf8 = [0; 4];
                bytes.extend_from_slice(scalar.encode_utf8(&mut utf8).as_bytes());
            }
            bytes.push(0xFE);
        }
        bytes.push(0xC0);
        rows += 1;
    }
    let unlisted = |value: u32| char::from_u32(value).is_some() && !listed[value as usize];
    let mut ranges = Vec::new();
    let mut value = 0;
    while value < 0x11_0000 {
        if !unlisted(value) {
            value += 1;
            continue;
        }
        let first = value;
        while value < 0x11_0000 && unlisted(value) {
            value += 1;
        }
        for end in [first, value - 1] {
            ranges.extend_from_slice(&end.to_le_bytes()[..3]);
        }
    }
    (bytes, rows, ranges)
}

/// `bytes` as the text of a Lilac string literal.
fn escaped(bytes: &[u8]) -> String {
    let mut literal = String::new();
    for byte in bytes {
        let _ = write!(literal, "\\x{byte:02X}");
    }
    literal
}

fn normalization_program() -> (String, usize) {
    let (bytes, rows, ranges) = packed_normalization();
    assert!(rows > 15_000, "only {rows} rows");
    let data = escaped(&bytes);
    let ranges = escaped(&ranges);
    let source = format!(
        r#"using Standard
using Standard.Collections
using Standard.Io

DATA: @byte_buffer => "{data}"
UNLISTED: @byte_buffer => "{ranges}"

main: function () nothing {{
    data: UnsafeSlice[Byte] = DATA
    at: Int = 0
    row: Int = 0
    failed: Int = 0
    loop if at < data.get_count() {{
        columns: List[String] = List[String].new()
        start: Int = at
        loop if data.get(at) != 0xC0 as Byte {{
            if data.get(at) == 0xFE as Byte {{
                column: String = String.new("")
                column.add_bytes_lossy(data.slice(Range.of(start, at)))
                columns.add(column)
                start = at + 1
            }}
            at += 1
        }}
        at += 1
        if not check(ref columns) {{
            print_line($"FAIL row {{row + 1}}")
            failed += 1
        }}
        row += 1
    }}

    // Every scalar Part 1 leaves out is its own NFC and NFD.
    unlisted: UnsafeSlice[Byte] = UNLISTED
    scalars: Int = 0
    encoded: @array(Byte, 4) = @array(Byte, 4) {{}}
    view: UnsafeSlice[Byte] = UnsafeSlice[Byte].new(ref @array_at(ref encoded, 0x0), 4)
    at = 0
    loop if at < unlisted.get_count() {{
        value: Uint32 = read3(unlisted, at)
        last: Uint32 = read3(unlisted, at + 3)
        loop if value <= last {{
            scalar: Scalar = Scalar.from(value) else {{
                print_line($"FAIL {{value}} is no scalar")
                break
            }}
            text: UnsafeSlice[Byte] = view.slice(Range.of(0, Standard.Unicode.encode(scalar, view)))
            if not Standard.Unicode.is_normalized(text, .Nfc) or not Standard.Unicode.is_normalized(text, .Nfd) {{
                print_line($"FAIL scalar {{value}} is not its own normal form")
                failed += 1
            }}
            scalars += 1
            value += 1
        }}
        at += 6
    }}
    print_line($"checked {{row}} rows and {{scalars}} scalars, {{failed}} failed")
}}

/// The 3 bytes from byte `at` of `bytes`, little-endian.
read3: function (bytes: UnsafeSlice[Byte], at: Int) value: Uint32 {{
    first: Byte = bytes.get(at)
    second: Byte = bytes.get(at + 1)
    third: Byte = bytes.get(at + 2)
    low: Uint32 = first
    middle: Uint32 = second
    high: Uint32 = third
    value = low + middle * 0x100 + high * 0x10000
}}

/// Whether `text` has exactly the bytes of `expected`.
same: function (text: ref String, expected: ref String) Bool =>
    Standard.Memory.equal_bytes(text.bytes().unsafe_slice(), expected.bytes().unsafe_slice())

/// Whether `form` of column `source` is column `target`.
gives: function (columns: ref List[String], source: Int, target: Int, form: Standard.Unicode.NormalForm) ok: Bool {{
    normal: String = columns.get(source).normalized(form)
    ok = same(ref normal, ref columns.get(target))
}}

/// Whether `a` and `b` are `==` both ways, order `.Equal` and hash alike.
equivalent: function (a: ref String, b: ref String) Bool =>
    a == b and b == a and a.compare(b) == .Equal and a.hash() == b.hash()

/// Whether a row's five columns keep UAX #15's NFC and NFD invariants.
check: function (columns: ref List[String]) ok: Bool {{
    ok = columns.get_count() == 5 as Int
    if not ok {{
        return
    }}
    // c2 = NFC(c1, c2, c3) and c4 = NFC(c4, c5).
    ok = gives(ref columns, 0, 1, .Nfc) and gives(ref columns, 1, 1, .Nfc) and gives(ref columns, 2, 1, .Nfc)
    ok = ok and gives(ref columns, 3, 3, .Nfc) and gives(ref columns, 4, 3, .Nfc)
    // c3 = NFD(c1, c2, c3) and c5 = NFD(c4, c5).
    ok = ok and gives(ref columns, 0, 2, .Nfd) and gives(ref columns, 1, 2, .Nfd) and gives(ref columns, 2, 2, .Nfd)
    ok = ok and gives(ref columns, 3, 4, .Nfd) and gives(ref columns, 4, 4, .Nfd)
    ok = ok and columns.get(1).is_normalized(.Nfc) and columns.get(2).is_normalized(.Nfd)
    ok = ok and columns.get(3).is_normalized(.Nfc) and columns.get(4).is_normalized(.Nfd)
    ok = ok and equivalent(ref columns.get(0), ref columns.get(1)) and equivalent(ref columns.get(0), ref columns.get(2))
    ok = ok and equivalent(ref columns.get(3), ref columns.get(4))
}}
"#
    );
    (source, rows)
}

/// The case rows packed (see the module comment), the row count, and the
/// ranges of `Cased` and `Case_Ignorable` over all scalars.
fn packed_case() -> (Vec<u8>, usize, Vec<u8>) {
    const UNICODE_DATA: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/unicode/ucd/UnicodeData.txt"
    ));
    const SPECIAL_CASING: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/unicode/ucd/SpecialCasing.txt"
    ));
    const CASE_FOLDING: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/unicode/ucd/CaseFolding.txt"
    ));
    const CORE_PROPERTIES: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/unicode/ucd/DerivedCoreProperties.txt"
    ));
    let scalars = |text: &str| -> String {
        text.split_whitespace()
            .map(|value| {
                let value = u32::from_str_radix(value, 16).expect("a code point");
                char::from_u32(value).expect("the files map scalars only")
            })
            .collect()
    };
    let fields = |line: &'static str| -> Vec<&'static str> {
        let line = line.split('#').next().unwrap_or("");
        line.split(';').map(str::trim).collect()
    };

    // Simple lower and upper, then full lower, upper and fold.
    let mut rows: BTreeMap<String, [String; 5]> = BTreeMap::new();
    let mut set = |scalar: &str, columns: &[usize], to: &str| {
        let row = rows
            .entry(scalar.to_owned())
            .or_insert_with(|| std::array::from_fn(|_| scalar.to_owned()));
        for &column in columns {
            to.clone_into(&mut row[column]);
        }
    };
    for line in UNICODE_DATA.lines() {
        let fields: Vec<&str> = line.split(';').collect();
        if !fields[12].is_empty() {
            set(&scalars(fields[0]), &[1, 3], &scalars(fields[12]));
        }
        if !fields[13].is_empty() {
            set(&scalars(fields[0]), &[0, 2], &scalars(fields[13]));
        }
    }
    for line in SPECIAL_CASING.lines() {
        let fields = fields(line);
        // A fifth field with text is a condition.
        if fields.len() >= 5 && fields[4].is_empty() {
            set(&scalars(fields[0]), &[2], &scalars(fields[1]));
            set(&scalars(fields[0]), &[3], &scalars(fields[3]));
        }
    }
    for line in CASE_FOLDING.lines() {
        let fields = fields(line);
        if fields.len() >= 3 && matches!(fields[1], "C" | "F") {
            set(&scalars(fields[0]), &[4], &scalars(fields[2]));
        }
    }
    let mut bytes = Vec::new();
    for (scalar, columns) in &rows {
        for column in std::iter::once(scalar).chain(columns) {
            bytes.extend_from_slice(column.as_bytes());
            bytes.push(0xFE);
        }
        bytes.push(0xC0);
    }

    let mut properties = vec![[0_u8; 2]; 0x11_0000];
    for line in CORE_PROPERTIES.lines() {
        let fields = fields(line);
        let property = match fields.get(1) {
            Some(&"Cased") => 0,
            Some(&"Case_Ignorable") => 1,
            _ => continue,
        };
        let (first, last) = fields[0].split_once("..").unwrap_or((fields[0], fields[0]));
        let end = |text| usize::from_str_radix(text, 16).expect("a code point");
        for answers in &mut properties[end(first)..=end(last)] {
            answers[property] = 1;
        }
    }
    let mut ranges = Vec::new();
    for (from, to) in [(0, 0xD800), (0xE000, 0x11_0000_usize)] {
        let mut first = from;
        for next in from + 1..=to {
            if next < to && properties[next] == properties[first] {
                continue;
            }
            for end in [first, next - 1] {
                ranges.extend_from_slice(&end.to_le_bytes()[..3]);
            }
            ranges.extend_from_slice(&properties[first]);
            first = next;
        }
    }
    (bytes, rows.len(), ranges)
}

#[allow(clippy::too_many_lines)] // One program's source.
fn case_program() -> (String, usize) {
    let (bytes, rows, ranges) = packed_case();
    assert!(rows > 2_500, "only {rows} rows");
    let data = escaped(&bytes);
    let ranges = escaped(&ranges);
    let source = format!(
        r#"using Standard
using Standard.Collections
using Standard.Io
using Standard.Unicode as Unicode

DATA: @byte_buffer => "{data}"
PROPERTIES: @byte_buffer => "{ranges}"

main: function () nothing {{
    data: UnsafeSlice[Byte] = DATA
    at: Int = 0
    row: Int = 0
    failed: Int = 0
    mapped: Set[Uint32] = Set[Uint32].new()
    loop if at < data.get_count() {{
        columns: List[String] = List[String].new()
        start: Int = at
        loop if data.get(at) != 0xC0 as Byte {{
            if data.get(at) == 0xFE as Byte {{
                columns.add(String.from_bytes_lossy(data.slice(Range.of(start, at))))
                start = at + 1
            }}
            at += 1
        }}
        at += 1
        scalar: Scalar = only(ref columns.get(0))
        mapped.add(scalar.value())
        if not check(scalar, ref columns) {{
            print_line($"FAIL {{columns.get(0)}} (U+{{scalar.value().hex()}})")
            failed += 1
        }}
        row += 1
    }}

    properties: UnsafeSlice[Byte] = PROPERTIES
    scalars: Int = 0
    at = 0
    loop if at < properties.get_count() {{
        value: Uint32 = read3(properties, at)
        last: Uint32 = read3(properties, at + 3)
        cased: Bool = properties.get(at + 6) != 0
        ignorable: Bool = properties.get(at + 7) != 0
        loop if value <= last {{
            scalar: Scalar = Scalar.from(value) else {{
                print_line($"FAIL {{value}} is no scalar")
                break
            }}
            if Unicode.is_cased(value) != cased or Unicode.is_case_ignorable(value) != ignorable {{
                print_line($"FAIL {{value}} has other case properties")
                failed += 1
            }}
            if not mapped.contains(value) and not (stays(scalar, .Lower) and stays(scalar, .Upper) and stays(scalar, .Fold)) {{
                print_line($"FAIL {{value}} maps to something else")
                failed += 1
            }}
            scalars += 1
            value += 1
        }}
        at += 8
    }}
    print_line($"checked {{row}} rows and {{scalars}} scalars, {{failed}} failed")
}}

/// The 3 bytes from byte `at` of `bytes`, little-endian.
read3: function (bytes: UnsafeSlice[Byte], at: Int) value: Uint32 {{
    low: Uint32 = bytes.get(at) as Uint32
    middle: Uint32 = bytes.get(at + 1) as Uint32
    high: Uint32 = bytes.get(at + 2) as Uint32
    value = low + middle * 0x100 + high * 0x10000
}}

/// The one scalar of `text`.
only: function (text: readonly String) scalar: Scalar {{
    scalars: StringScalarView = text.scalars()
    found: Scalar = scalars.next() else {{
        @panic("an empty column")
    }}
    scalar = found
}}

/// Whether `mapping` leaves `scalar` as it is.
stays: function (scalar: Scalar, mapping: Unicode.CaseMapping) Bool => becomes(scalar, mapping, $"{{scalar}}")

/// Whether `mapping` makes `scalar` exactly `expected`.
becomes: function (scalar: Scalar, mapping: Unicode.CaseMapping, expected: String) same: Bool {{
    first: Uint32, second: Uint32, third: Uint32, count: Int = Unicode.map_case(scalar.value(), mapping)
    text: String = $"{{first as @bit32 as Scalar}}"
    if count > 1 {{
        text.add($"{{second as @bit32 as Scalar}}")
    }}
    if count > 2 {{
        text.add($"{{third as @bit32 as Scalar}}")
    }}
    same = text.bytes() == expected.bytes()
}}

/// Whether a row's scalar maps to its other five columns.
check: function (scalar: Scalar, columns: ref List[String]) ok: Bool {{
    ok = scalar.to_lowercase() == only(ref columns.get(1)) and scalar.to_uppercase() == only(ref columns.get(2))
    ok = ok and becomes(scalar, .Lower, columns.get(3)) and becomes(scalar, .Upper, columns.get(4))
    ok = ok and becomes(scalar, .Fold, columns.get(5))
    // The same through a string, which composes before it folds.
    text: String = columns.get(0)
    ok = ok and text.lowercased().bytes() == columns.get(3).bytes()
    ok = ok and text.uppercased().bytes() == columns.get(4).bytes()
    ok = ok and text.case_folded() == columns.get(5)
}}
"#
    );
    (source, rows)
}

/// `Unicode.GeneralCategory`'s variants, by Unicode's names for them.
const CATEGORIES: [(&str, &str); 30] = [
    ("Lu", "UppercaseLetter"),
    ("Ll", "LowercaseLetter"),
    ("Lt", "TitlecaseLetter"),
    ("Lm", "ModifierLetter"),
    ("Lo", "OtherLetter"),
    ("Mn", "NonspacingMark"),
    ("Mc", "SpacingMark"),
    ("Me", "EnclosingMark"),
    ("Nd", "DecimalNumber"),
    ("Nl", "LetterNumber"),
    ("No", "OtherNumber"),
    ("Pc", "ConnectorPunctuation"),
    ("Pd", "DashPunctuation"),
    ("Ps", "OpenPunctuation"),
    ("Pe", "ClosePunctuation"),
    ("Pi", "InitialPunctuation"),
    ("Pf", "FinalPunctuation"),
    ("Po", "OtherPunctuation"),
    ("Sm", "MathSymbol"),
    ("Sc", "CurrencySymbol"),
    ("Sk", "ModifierSymbol"),
    ("So", "OtherSymbol"),
    ("Zs", "SpaceSeparator"),
    ("Zl", "LineSeparator"),
    ("Zp", "ParagraphSeparator"),
    ("Cc", "Control"),
    ("Cf", "Format"),
    ("Cs", "Surrogate"),
    ("Co", "PrivateUse"),
    ("Cn", "Unassigned"),
];

/// The ranges of scalars of one kind (see the module comment).
fn packed_kinds() -> Vec<u8> {
    const UNICODE_DATA: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/unicode/ucd/UnicodeData.txt"
    ));
    const CORE_PROPERTIES: &str = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/unicode/ucd/DerivedCoreProperties.txt"
    ));
    let end = |text: &str| usize::from_str_radix(text, 16).expect("a code point");
    let number = |name: &str| {
        let at = CATEGORIES.iter().position(|(short, _)| *short == name);
        u8::try_from(at.expect("a category")).expect("few categories")
    };

    let mut kinds = vec![[number("Cn"), 0, 0]; 0x11_0000];
    let mut block = None;
    for line in UNICODE_DATA.lines() {
        let fields: Vec<&str> = line.split(';').collect();
        let last = end(fields[0]);
        if fields[1].ends_with("First>") {
            block = Some(last);
            continue;
        }
        let digit = fields[6].parse::<u8>().map_or(0, |digit| digit + 1);
        for kind in &mut kinds[block.take().unwrap_or(last)..=last] {
            *kind = [number(fields[2]), 0, digit];
        }
    }
    for line in CORE_PROPERTIES.lines() {
        let line = line.split('#').next().unwrap_or("");
        let Some((points, property)) = line.split_once(';') else {
            continue;
        };
        let flag = match property.trim() {
            "Alphabetic" => 1,
            "Uppercase" => 2,
            "Lowercase" => 4,
            _ => continue,
        };
        let points = points.trim();
        let (first, last) = points.split_once("..").unwrap_or((points, points));
        for kind in &mut kinds[end(first)..=end(last)] {
            kind[1] |= flag;
        }
    }

    let mut ranges = Vec::new();
    for (from, to) in [(0, 0xD800), (0xE000, 0x11_0000_usize)] {
        let mut first = from;
        for next in from + 1..=to {
            if next < to && kinds[next] == kinds[first] {
                continue;
            }
            for end in [first, next - 1] {
                ranges.extend_from_slice(&end.to_le_bytes()[..3]);
            }
            ranges.extend_from_slice(&kinds[first]);
            first = next;
        }
    }
    ranges
}

fn kinds_program() -> String {
    let ranges = escaped(&packed_kinds());
    let mut names = String::new();
    for (number, (_, name)) in CATEGORIES.iter().enumerate() {
        writeln!(names, "    {number} => .{name}").expect("a string takes any text");
    }
    format!(
        r#"using Standard
using Standard.Io
using Standard.Unicode as Unicode

KINDS: @byte_buffer => "{ranges}"

main: function () nothing {{
    kinds: UnsafeSlice[Byte] = KINDS
    at: Int = 0
    scalars: Int = 0
    failed: Int = 0

    loop if at < kinds.get_count() {{
        value: Uint32 = read3(kinds, at)
        last: Uint32 = read3(kinds, at + 3)

        loop if value <= last {{
            scalar: Scalar = Scalar.from(value) else {{
                print_line($"FAIL {{value}} is no scalar")
                break
            }}

            if not is_kind(scalar, kinds.get(at + 6), kinds.get(at + 7), kinds.get(at + 8)) {{
                print_line($"FAIL {{value.hex()}} is of another kind")
                failed += 1
            }}

            scalars += 1
            value += 1
        }}

        at += 9
    }}

    print_line($"checked {{scalars}} scalars, {{failed}} failed")
}}

/// The 3 bytes from byte `at` of `bytes`, little-endian.
read3: function (bytes: UnsafeSlice[Byte], at: Int) Uint32 =>
    bytes.get(at) as Uint32 + bytes.get(at + 1) as Uint32 * 0x100 + bytes.get(at + 2) as Uint32 * 0x10000

/// The category Unicode's files name `number`th.
category: function (number: Byte) Unicode.GeneralCategory => match number {{
{names}}} else @panic("no such category")

/// Whether bit `bit` of `flags` is set.
has: function (flags: Byte, bit: Byte) Bool => flags / bit % 2 == 1

is_kind: function (scalar: Scalar, number: Byte, flags: Byte, digit: Byte) same: Bool {{
    same = scalar.general_category() == category(number)
    same = same and scalar.is_letter() == has(flags, 1)
    same = same and scalar.is_uppercase() == has(flags, 2)
    same = same and scalar.is_lowercase() == has(flags, 4)
    same = same and scalar.is_digit() == (digit != 0)
    found: Int = if scalar.digit_value() -> value: Int then value + 1 else 0
    same = same and found == digit as Int
}}
"#
    )
}

/// Builds `source` as `name` in Debug and Release, runs it, and returns
/// each failure: its `FAIL` lines, or not printing `finished`.
fn run_both_modes(name: &str, source: &str, finished: &str) -> Vec<String> {
    let Some(sysroot) = support::sysroot() else {
        eprintln!("skipping: no lld");
        return Vec::new();
    };
    let dir = std::env::temp_dir().join(format!("lilac-unicode-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("creates scratch dir");
    let file = format!("{name}.lilac");
    std::fs::write(dir.join(&file), source).expect("writes the program");
    let standard = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/Standard");
    let failures = support::parallel(&["debug", "release"], |mode| {
        let exe = dir.join(format!("{name}-{mode}{}", std::env::consts::EXE_SUFFIX));
        let build = Command::new(env!("CARGO_BIN_EXE_lilac"))
            .args(["build", "-q"])
            .arg(format!("--lib=Standard={}", standard.display()))
            .arg(format!("--mode={mode}"))
            .arg(format!(
                "--build-dir={}",
                dir.join(format!("build-{mode}")).display()
            ))
            .arg("-o")
            .arg(&exe)
            .arg(&file)
            .current_dir(&dir)
            .env("LILAC_SYSROOT", &sysroot)
            .env("NO_COLOR", "1")
            .output()
            .expect("runs lilac");
        assert!(
            build.status.success(),
            "{mode} build failed:\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let run = Command::new(&exe).output().expect("runs the program");
        let output = String::from_utf8_lossy(&run.stdout).into_owned();
        let mut failures: Vec<String> = output
            .lines()
            .filter(|line| line.starts_with("FAIL"))
            .map(|line| format!("{mode}: {line}"))
            .collect();
        if !output.contains(finished) || !run.status.success() {
            failures.push(format!(
                "{mode}: did not finish ({:?}):\n{output}{}",
                run.status,
                String::from_utf8_lossy(&run.stderr)
            ));
        }
        failures
    })
    .concat();
    let _ = std::fs::remove_dir_all(&dir);
    failures
}

#[test]
fn graphemes_match_the_unicode_conformance_file() {
    let (source, rows) = program();
    let failures = run_both_modes("graphemes", &source, &format!("checked {rows} rows"));
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn normalization_matches_the_unicode_conformance_file() {
    let (source, rows) = normalization_program();
    let finished = format!("checked {rows} rows and ");
    let failures = run_both_modes("normalization", &source, &finished);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn case_mapping_matches_the_unicode_data_files() {
    let (source, rows) = case_program();
    let finished = format!("checked {rows} rows and 1112064 scalars");
    let failures = run_both_modes("case", &source, &finished);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn every_scalar_is_of_its_kind() {
    let finished = "checked 1112064 scalars, 0 failed";
    let failures = run_both_modes("kinds", &kinds_program(), finished);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
