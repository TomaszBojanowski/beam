// SPDX-License-Identifier: GPL-3.0-or-later

//! Filling in translated texts.

/// Replaces "{name}" in a translated text with the value of `name`. In one pass, as the values may
/// come from the network and contain anything.
pub fn fill(text: &str, values: &[(&str, &str)]) -> String {
    let mut filled = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        filled.push_str(&rest[..start]);
        rest = &rest[start..];
        let found = values.iter().find_map(|(name, value)| {
            let after = rest[1..].strip_prefix(name)?.strip_prefix('}')?;
            Some((value, after))
        });
        if let Some((value, after)) = found {
            filled.push_str(value);
            rest = after;
        } else {
            filled.push('{');
            rest = &rest[1..];
        }
    }
    filled + rest
}

/// A number for `ngettext`.
pub fn number(count: usize) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_not_filled_again() {
        let values = [("device", "{size} {device}"), ("size", "3 MB")];
        assert_eq!(
            fill("{device} wants to send ({size})", &values),
            "{size} {device} wants to send (3 MB)"
        );
        assert_eq!(fill("{other} { {}", &values), "{other} { {}");
        assert_eq!(fill("", &values), "");
    }
}
