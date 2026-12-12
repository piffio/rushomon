use rand::RngExt;

const BASE62_CHARS: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
// Standard Flickr Base58 Alphabet (no 0, O, I, or l)
const BASE58_CHARS: &[u8] = b"123456789abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ";

/// Character set: 0-9, A-Z, a-z (62 chars)
/// Combinations: 62^6 = 56,800,235,584 (56.8 billion)
/// Collision probability: < 0.01% at 1M links
pub const DEFAULT_MIN_RANDOM_CODE_LENGTH: usize = 6;
pub const DEFAULT_MIN_CUSTOM_CODE_LENGTH: usize = 3;
pub const DEFAULT_SYSTEM_MIN_CODE_LENGTH: usize = 1;
pub const MAX_SHORT_CODE_LENGTH: usize = 100;
pub const DEFAULT_COLLISION_THRESHOLD: usize = 3;

/// Generate a random base62 short code
#[must_use]
pub fn generate_short_code() -> String {
    generate_short_code_with_length(DEFAULT_MIN_RANDOM_CODE_LENGTH)
}

/// Generate a random base62 short code with custom length
#[must_use]
pub fn generate_short_code_with_length(length: usize) -> String {
    generate_short_code_with_charset(length, false)
}

/// Generate a random short code with custom length, optionally excluding
/// ambiguous characters (0, O, I, l) by using the Base58 alphabet
#[must_use]
pub fn generate_short_code_with_charset(length: usize, exclude_ambiguous: bool) -> String {
    let mut rng = rand::rng();
    let charset = if exclude_ambiguous {
        BASE58_CHARS
    } else {
        BASE62_CHARS
    };

    (0..length)
        .map(|_| {
            let idx = rng.random_range(0..charset.len());
            charset[idx] as char
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_short_code_returns_correct_length() {
        let code = generate_short_code();
        assert_eq!(code.len(), DEFAULT_MIN_RANDOM_CODE_LENGTH);
    }

    #[test]
    fn test_generate_short_code_only_alphanumeric() {
        let code = generate_short_code();
        assert!(code.chars().all(|c| c.is_alphanumeric()));
    }

    #[test]
    fn test_generate_short_code_uses_base62_charset() {
        let code = generate_short_code();
        for c in code.chars() {
            assert!(
                c.is_ascii_digit() || c.is_ascii_uppercase() || c.is_ascii_lowercase(),
                "Character {} not in base62 charset",
                c
            );
        }
    }

    #[test]
    fn test_generate_short_code_uniqueness() {
        // Generate 100 codes and ensure they're all different
        let mut codes = std::collections::HashSet::new();
        for _ in 0..100 {
            let code = generate_short_code();
            codes.insert(code);
        }
        // Very high probability all 100 are unique with 56.8B combinations
        assert_eq!(codes.len(), 100);
    }

    #[test]
    fn test_generate_short_code_not_empty() {
        let code = generate_short_code();
        assert!(!code.is_empty());
    }

    #[test]
    fn test_generate_short_code_multiple_calls_different() {
        let code1 = generate_short_code();
        let code2 = generate_short_code();
        let code3 = generate_short_code();
        // While not guaranteed, extremely unlikely to be equal
        assert_ne!(code1, code2);
        assert_ne!(code2, code3);
        assert_ne!(code1, code3);
    }

    #[test]
    fn test_generate_base58_excludes_ambiguous_chars() {
        // Generate 100 codes at 20 characters long to ensure a massive sample size
        for _ in 0..100 {
            let code = generate_short_code_with_charset(20, true);

            // Mathematically guarantee these characters never appear
            assert!(!code.contains('0'), "Generated code contained a zero!");
            assert!(!code.contains('O'), "Generated code contained a capital O!");
            assert!(!code.contains('I'), "Generated code contained a capital I!");
            assert!(
                !code.contains('l'),
                "Generated code contained a lowercase l!"
            );
        }
    }

    #[test]
    fn test_generate_base62_normal() {
        // Just verify the default generator still works and produces the right length
        let code = generate_short_code_with_charset(10, false);
        assert_eq!(code.len(), 10);
    }
}
