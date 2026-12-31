//! Subsequence fuzzy matching with scoring and highlight positions.
//! Ported from `lib/fuzzy.rb` so scoring and highlights match the spec suite.

pub struct Entry {
    pub text: String,
    pub base_score: f64,
}

pub struct Match {
    pub text: String,
    /// Character indices of matched characters, as in `lib/fuzzy.rb`.
    pub positions: Vec<usize>,
    pub score: f64,
}

pub fn is_word_boundary(c: char) -> bool {
    !c.is_ascii_alphanumeric()
}

/// Match `query` against `entries`. Returns matches sorted by descending score.
pub fn fuzzy_match(entries: &[Entry], query: &str) -> Vec<Match> {
    let query_chars: Vec<char> = query.to_lowercase().chars().collect();
    let mut results: Vec<Match> = Vec::new();

    for entry in entries {
        let text_chars: Vec<char> = entry.text.to_lowercase().chars().collect();
        let mut positions: Vec<usize> = Vec::new();
        let mut score = entry.base_score;

        if query_chars.is_empty() {
            results.push(Match {
                text: entry.text.clone(),
                positions,
                score,
            });
            continue;
        }

        let mut last_pos: Option<usize> = None;
        let mut pos = 0usize;
        let mut matched = true;

        for qc in &query_chars {
            let mut found = None;
            let mut i = pos;
            while i < text_chars.len() {
                if text_chars[i] == *qc {
                    found = Some(i);
                    break;
                }
                i += 1;
            }
            let found = match found {
                Some(idx) => idx,
                None => {
                    matched = false;
                    break;
                }
            };
            positions.push(found);
            score += 1.0;

            if found == 0 || is_word_boundary(text_chars[found - 1]) {
                score += 1.0;
            }

            if let Some(prev) = last_pos {
                let gap = found - prev - 1;
                score += 2.0 / ((gap + 1) as f64).sqrt();
            }
            last_pos = Some(found);
            pos = found + 1;
        }

        if !matched {
            continue;
        }

        if let Some(last) = last_pos {
            score *= query_chars.len() as f64 / (last + 1) as f64;
        }
        score *= 10.0 / (entry.text.chars().count() as f64 + 10.0);

        results.push(Match {
            text: entry.text.clone(),
            positions,
            score,
        });
    }

    results.sort_by(|a, b| b.score.total_cmp(&a.score));
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_query_returns_base_scores() {
        let entries = vec![
            Entry { text: "2025-01-01-alpha".into(), base_score: 5.0 },
            Entry { text: "beta".into(), base_score: 2.0 },
        ];
        let out = fuzzy_match(&entries, "");
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].text, "2025-01-01-alpha");
        assert_eq!(out[0].score, 5.0);
        assert!(out[0].positions.is_empty());
    }

    #[test]
    fn subsequence_positions_and_ranking() {
        let entries = vec![
            Entry { text: "2025-11-01-redis-server".into(), base_score: 3.0 },
            Entry { text: "redis".into(), base_score: 0.0 },
        ];
        let out = fuzzy_match(&entries, "rds");
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].text, "redis");
        let dated = out.iter().find(|m| m.text.starts_with("2025")).unwrap();
        assert_eq!(dated.positions, vec![11, 13, 15]);
        assert!(dated.score > 0.0);
    }
}
