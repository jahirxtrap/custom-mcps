use std::collections::HashMap;

fn longest_match(
    a: &[char],
    b: &[char],
    index: &HashMap<char, Vec<usize>>,
    range: (usize, usize, usize, usize),
) -> (usize, usize, usize) {
    let (alo, ahi, blo, bhi) = range;
    let (mut best_i, mut best_j, mut best_size) = (alo, blo, 0);
    let mut lengths: HashMap<usize, usize> = HashMap::new();
    for (i, ch) in a.iter().enumerate().take(ahi).skip(alo) {
        let mut next: HashMap<usize, usize> = HashMap::new();
        for &j in index.get(ch).map(Vec::as_slice).unwrap_or_default() {
            if j < blo {
                continue;
            }
            if j >= bhi {
                break;
            }
            let size = j
                .checked_sub(1)
                .and_then(|previous| lengths.get(&previous))
                .copied()
                .unwrap_or(0)
                + 1;
            next.insert(j, size);
            if size > best_size {
                (best_i, best_j, best_size) = (i + 1 - size, j + 1 - size, size);
            }
        }
        lengths = next;
    }
    while best_i > alo && best_j > blo && a[best_i - 1] == b[best_j - 1] {
        (best_i, best_j, best_size) = (best_i - 1, best_j - 1, best_size + 1);
    }
    while best_i + best_size < ahi && best_j + best_size < bhi && a[best_i + best_size] == b[best_j + best_size] {
        best_size += 1;
    }
    (best_i, best_j, best_size)
}

pub fn ratio(a: &str, b: &str) -> f64 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut index: HashMap<char, Vec<usize>> = HashMap::new();
    for (position, ch) in b.iter().enumerate() {
        index.entry(*ch).or_default().push(position);
    }
    let mut queue = vec![(0, a.len(), 0, b.len())];
    let mut matched = 0;
    while let Some(range) = queue.pop() {
        let (alo, ahi, blo, bhi) = range;
        let (i, j, size) = longest_match(&a, &b, &index, range);
        if size > 0 {
            matched += size;
            if alo < i && blo < j {
                queue.push((alo, i, blo, j));
            }
            if i + size < ahi && j + size < bhi {
                queue.push((i + size, ahi, j + size, bhi));
            }
        }
    }
    let total = a.len() + b.len();
    if total == 0 {
        1.0
    } else {
        2.0 * matched as f64 / total as f64
    }
}

pub fn close_match<'a>(word: &str, possibilities: &[&'a str], cutoff: f64) -> Option<&'a str> {
    possibilities
        .iter()
        .map(|candidate| (ratio(candidate, word), *candidate))
        .filter(|(score, _)| *score >= cutoff)
        .max_by(|left, right| left.0.total_cmp(&right.0).then(left.1.cmp(right.1)))
        .map(|(_, candidate)| candidate)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ratio_matches_python_sequence_matcher() {
        assert_eq!(ratio("commit", "commits"), 12.0 / 13.0);
        assert_eq!(ratio("abcd", "bcde"), 0.75);
        assert_eq!(
            close_match("commits", &["code", "commit", "scope"], 0.6),
            Some("commit")
        );
        assert_eq!(close_match("zzz", &["code", "commit"], 0.6), None);
    }
}
