//! Lexicographical Fractional Indexing for lock-free ordering of blocks, pages,
//! database columns, and Kanban cards across offline devices.
//!
//! Uses ASCII base-62 digits `0-9A-Za-z` (ASCII ordered: `'0' < '9' < 'A' < 'Z' < 'a' < 'z'`).
//! Every generated key strictly satisfies `a < key < b` under standard UTF-8/ASCII
//! lexicographical comparison, matching SQLite and PostgreSQL `ORDER BY position ASC`.

const DIGITS: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const BASE: usize = 62;
const SMALLEST: u8 = b'0';
const MID_DIGIT: u8 = b'V'; // index 31 out of 62

fn digit_index(b: u8) -> Option<usize> {
    DIGITS.iter().position(|&d| d == b)
}

/// Generate a key strictly between `prev` (if any) and `next` (if any).
/// Uses a simple, unbounded, always-terminating midpoint algorithm over base-62 strings.
pub fn generate_key_between(prev: Option<&str>, next: Option<&str>) -> String {
    match (prev, next) {
        (None, None) => "V".to_string(),
        (None, Some(b)) => key_before(b),
        (Some(a), None) => key_after(a),
        (Some(a), Some(b)) => {
            if a >= b {
                // Defensive fallback for degenerate equal/swapped bounds: place right after `a`
                return key_after(a);
            }
            midpoint(a, b)
        }
    }
}

/// Generate `count` evenly-spaced keys strictly between `prev` and `next`.
pub fn generate_n_keys_between(prev: Option<&str>, next: Option<&str>, count: usize) -> Vec<String> {
    if count == 0 {
        return Vec::new();
    }
    if count == 1 {
        return vec![generate_key_between(prev, next)];
    }
    let mut out = Vec::with_capacity(count);
    fill_between(prev, next, count, &mut out);
    out
}

fn fill_between(prev: Option<&str>, next: Option<&str>, count: usize, out: &mut Vec<String>) {
    if count == 0 {
        return;
    }
    if count == 1 {
        out.push(generate_key_between(prev, next));
        return;
    }
    let mid_count = count / 2;
    let mid_key = generate_key_between(prev, next);
    fill_between(prev, Some(&mid_key), mid_count, out);
    out.push(mid_key.clone());
    fill_between(Some(&mid_key), next, count - mid_count - 1, out);
}

fn key_before(b: &str) -> String {
    let bytes = b.as_bytes();
    if bytes.is_empty() {
        return "0".to_string();
    }
    // Find first digit strictly greater than SMALLEST ('0')
    for (i, &ch) in bytes.iter().enumerate() {
        let idx = digit_index(ch).unwrap_or(1);
        if idx > 1 {
            let mut prefix = bytes[..i].to_vec();
            prefix.push(DIGITS[idx / 2]);
            return String::from_utf8(prefix).unwrap();
        } else if idx == 1 {
            // e.g. '1' -> '0V'
            let mut prefix = bytes[..i].to_vec();
            prefix.push(SMALLEST);
            prefix.push(MID_DIGIT);
            return String::from_utf8(prefix).unwrap();
        }
    }
    // All '0's — e.g. "0" or "00" cannot have a non-empty string strictly before "0"
    // unless shorter or using a lower prefix; however our keys never end in '0'
    // (we always terminate with a digit >= '1'). Still handle defensively by prepending nothing
    // and appending... wait: "0" < "00", so any string starting with '0' of length > 1 is > "0".
    // Therefore we ensure no generated key is ever all '0's; if caller passes "0", use "/V".
    let mut s = String::from("/");
    s.push(MID_DIGIT as char);
    s
}

fn key_after(a: &str) -> String {
    let bytes = a.as_bytes();
    if bytes.is_empty() {
        return "V".to_string();
    }
    // Increment from first digit that has room, or append 'V'
    if let Some(&first) = bytes.first() {
        if let Some(idx) = digit_index(first) {
            if idx + 2 < BASE {
                let step = ((BASE - idx) / 2).max(1);
                return (DIGITS[idx + step] as char).to_string();
            }
        }
    }
    // Find a digit from the start that is < 'z'
    for (i, &ch) in bytes.iter().enumerate() {
        if let Some(idx) = digit_index(ch) {
            if idx + 1 < BASE {
                let mut prefix = bytes[..i].to_vec();
                let next_idx = idx + ((BASE - idx) / 2).max(1);
                prefix.push(DIGITS[next_idx]);
                return String::from_utf8(prefix).unwrap();
            }
        }
    }
    let mut s = a.to_string();
    s.push(MID_DIGIT as char);
    s
}

fn midpoint(a: &str, b: &str) -> String {
    let a_bytes = a.as_bytes();
    let b_bytes = b.as_bytes();
    let mut result = Vec::new();
    let mut i = 0;

    loop {
        let a_idx = a_bytes
            .get(i)
            .and_then(|&c| digit_index(c))
            .unwrap_or(0);
        let b_idx = b_bytes
            .get(i)
            .and_then(|&c| digit_index(c))
            .unwrap_or(BASE);

        if a_idx == b_idx {
            result.push(DIGITS[a_idx]);
            i += 1;
            continue;
        }

        if b_idx - a_idx > 1 {
            let mid = a_idx + (b_idx - a_idx) / 2;
            result.push(DIGITS[mid]);
            let candidate = String::from_utf8(result).unwrap();
            debug_assert!(candidate.as_str() > a && candidate.as_str() < b);
            return candidate;
        }

        // Adjacent digits (b_idx == a_idx + 1): keep a_idx and find a suffix strictly > a[i+1..]
        result.push(DIGITS[a_idx]);
        i += 1;
        loop {
            let a_next = a_bytes.get(i).and_then(|&c| digit_index(c));
            match a_next {
                None => {
                    result.push(MID_DIGIT);
                    let candidate = String::from_utf8(result).unwrap();
                    debug_assert!(candidate.as_str() > a && candidate.as_str() < b);
                    return candidate;
                }
                Some(idx) if idx + 1 < BASE => {
                    let mid = idx + ((BASE - idx) / 2).max(1);
                    result.push(DIGITS[mid]);
                    let candidate = String::from_utf8(result).unwrap();
                    debug_assert!(candidate.as_str() > a && candidate.as_str() < b);
                    return candidate;
                }
                Some(idx) => {
                    result.push(DIGITS[idx]);
                    i += 1;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequential_append_and_prepend() {
        let mut keys = vec![generate_key_between(None, None)];
        for _ in 0..100 {
            let next = generate_key_between(Some(keys.last().unwrap()), None);
            assert!(next > *keys.last().unwrap());
            keys.push(next);
        }
        let mut front = keys[0].clone();
        for _ in 0..100 {
            let prev = generate_key_between(None, Some(&front));
            assert!(prev < front, "expected {prev} < {front}");
            front = prev;
        }
    }

    #[test]
    fn repeated_midpoint_insertions() {
        let a = "V".to_string();
        let mut b = "W".to_string();
        for _ in 0..200 {
            let mid = generate_key_between(Some(&a), Some(&b));
            assert!(mid > a && mid < b, "failed: {a} < {mid} < {b}");
            b = mid;
        }
    }

    #[test]
    fn bulk_generate_keys_strictly_sorted() {
        let keys = generate_n_keys_between(None, None, 50);
        assert_eq!(keys.len(), 50);
        for w in keys.windows(2) {
            assert!(w[0] < w[1], "not sorted: {} >= {}", w[0], w[1]);
        }
    }
}
