//! What makes a name safe to write as a file on every platform MAE exports to
//! (Linux, macOS and Windows, principle #13), and the key under which two
//! names are the same file there. One definition, for every caller that turns
//! a stored name into a path.

/// The caseless key and the NFD length now live in `mae-names`, so a pure
/// crate can use them without this one (ADR-121 D2). Re-exported here, the
/// same functions, so no caller changes.
pub use mae_names::{fold_key, nfd_len};

/// Unicode general category Cf (format: zero-width and bidirectional
/// controls, soft hyphen, tags, …), from Unicode 15.1
/// `DerivedGeneralCategory.txt`. Invisible, and the bidi controls among them
/// can reorder what a reader sees, so a name carrying one looks like a name
/// without it. Listed by range because `std` has no category lookup: a
/// character added to Cf later would be missed here, never wrongly refused.
pub fn is_format_char(c: char) -> bool {
    const CF: &[(u32, u32)] = &[
        (0x00AD, 0x00AD),
        (0x0600, 0x0605),
        (0x061C, 0x061C),
        (0x06DD, 0x06DD),
        (0x070F, 0x070F),
        (0x0890, 0x0891),
        (0x08E2, 0x08E2),
        (0x180E, 0x180E),
        (0x200B, 0x200F),
        (0x202A, 0x202E),
        (0x2060, 0x2064),
        (0x2066, 0x206F),
        (0xFEFF, 0xFEFF),
        (0xFFF9, 0xFFFB),
        (0x110BD, 0x110BD),
        (0x110CD, 0x110CD),
        (0x13430, 0x1343F),
        (0x1BCA0, 0x1BCA3),
        (0x1D173, 0x1D17A),
        (0xE0001, 0xE0001),
        (0xE0020, 0xE007F),
    ];
    let c = c as u32;
    CF.iter().any(|&(lo, hi)| (lo..=hi).contains(&c))
}

/// Characters Windows refuses in a file name (besides `/`, `\` and the
/// controls, which every caller refuses already).
pub const WINDOWS_FORBIDDEN: &[char] = &['<', '>', ':', '"', '|', '?', '*'];

/// Windows' reserved device names. `CON.png` opens the console, not a file.
/// The set is Python's `ntpath.isreserved` (3.13), which follows Microsoft's
/// "Naming Files, Paths, and Namespaces": the superscript-digit ports and the
/// console handles are reserved too.
const WINDOWS_DEVICES: &[&str] = &[
    "CON",
    "PRN",
    "AUX",
    "NUL",
    "CONIN$",
    "CONOUT$",
    "COM1",
    "COM2",
    "COM3",
    "COM4",
    "COM5",
    "COM6",
    "COM7",
    "COM8",
    "COM9",
    "COM\u{b9}",
    "COM\u{b2}",
    "COM\u{b3}",
    "LPT1",
    "LPT2",
    "LPT3",
    "LPT4",
    "LPT5",
    "LPT6",
    "LPT7",
    "LPT8",
    "LPT9",
    "LPT\u{b9}",
    "LPT\u{b2}",
    "LPT\u{b3}",
];

/// Whether Windows reads `name` as a device, case-insensitively and with or
/// without an extension: the part before the first `.`, trailing spaces
/// removed (`CON .png` is the console too), is a reserved name.
pub fn is_windows_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or("").trim_end_matches(' ');
    WINDOWS_DEVICES.iter().any(|d| d.eq_ignore_ascii_case(stem))
}

#[cfg(test)]
#[path = "portable_name_key_tests.rs"]
mod key_tests;
