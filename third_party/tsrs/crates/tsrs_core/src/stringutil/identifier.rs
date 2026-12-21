use super::rangetable::Rune;

// IsUnicodeIdentifierStart reports whether ch may begin an ECMAScript
// identifier, i.e. whether it has the Unicode ID_Start (or Other_ID_Start)
// property. unicode-id-start is pinned to Unicode 15.1.0 to match Go's tables.
pub fn is_unicode_identifier_start(ch: Rune) -> bool {
    char::from_u32(ch).is_some_and(|c| {
        unicode_ident::is_xid_start(c)
            || matches!(c, '\u{1885}' | '\u{1886}' | '\u{2118}' | '\u{212E}' | '\u{309B}' | '\u{309C}')
    })
}

// IsUnicodeIdentifierPart reports whether ch may appear after the first
// character of an ECMAScript identifier, i.e. whether it has the Unicode
// ID_Continue (or Other_ID_Continue) property, which also includes ID_Start.
pub fn is_unicode_identifier_part(ch: Rune) -> bool {
    char::from_u32(ch).is_some_and(|c| {
        unicode_ident::is_xid_continue(c)
            || matches!(
                c,
                '\u{1885}'
                    | '\u{1886}'
                    | '\u{2118}'
                    | '\u{212E}'
                    | '\u{309B}'
                    | '\u{309C}'
                    | '\u{00B7}'
                    | '\u{0387}'
                    | '\u{1369}'..='\u{1371}'
                    | '\u{19DA}'
            )
    })
}
