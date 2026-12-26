//! What apps and windows are called in the lists that a viewer gets.

/// A name for the viewer, which only takes letters, digits and a few signs.
pub fn code(id: &str) -> String {
    let mut code = String::new();
    for byte in id.bytes() {
        match byte {
            b'.' | b'-' if code.is_empty() => code += &format!("_{byte:02X}"),
            b'.' | b'-' | b'_' => code.push(byte.into()),
            byte if byte.is_ascii_alphanumeric() => code.push(byte.into()),
            _ => code += &format!("_{byte:02X}"),
        }
    }
    code
}

/// Password managers stay here, and so do the windows of other computers.
pub fn shareable(name: &str, id: &str) -> bool {
    const PRIVATE: [&str; 9] = [
        "1password",
        "bitwarden",
        "keepass",
        "lastpass",
        "dashlane",
        "proton pass",
        "proton-pass",
        "seahorse",
        "gcr-prompter",
    ];
    let both = format!("{name} {id}").to_lowercase();
    !id.starts_with("omaportal") && !PRIVATE.iter().any(|private| both.contains(private))
}

/// One line without anything that isn't text.
pub fn clean(text: &str) -> String {
    let text = text.replace(char::is_control, " ");
    text.trim().chars().take(400).collect()
}

#[test]
fn names_that_the_viewer_takes() {
    assert_eq!(code("org.gnome.Nautilus"), "org.gnome.Nautilus");
    assert_eq!(code("Google Maps"), "Google_20Maps");
    assert_eq!(code("書"), "_E6_9B_B8");
    assert_eq!(code("-x.y-"), "_2Dx.y-");
    assert!(shareable("Mail", "org.example.Mail"));
    for (name, id) in [
        ("1Password", "1password"),
        ("Vault", "com.bitwarden.desktop"),
        ("Notes", "omaportal-mirror-0123456789abcdef-com.apple.Notes"),
    ] {
        assert!(!shareable(name, id), "{id}");
    }
    assert_eq!(clean(" a\tb\u{1b}c\n"), "a b c");
}
