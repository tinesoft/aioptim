//! What the user keeps telling the agent: the same correction, or the same pasted block.
//!
//! The database only holds hashes (ADR 0002), so two texts can't be compared: they match when
//! they share a subject. Each text gets many small subjects, and `findings` folds those that the
//! same sessions share into one (ADR 0006).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use regex::Regex;

use super::{Hit, RuleId, Timeline};
use crate::model::{estimate_tokens, Event};
use crate::redact::redact;

/// Lines in a block that counts as pasted.
const BLOCK: usize = 10;
/// Subjects kept for one prompt, about.
const MAX_BLOCKS: usize = 64;
/// A longer sentence is a task, not a correction.
const MAX_WORDS: usize = 40;
/// Words compared in one sentence: 8 give 56 groups of 3.
const MAX_KEYS: usize = 8;

pub(super) fn detect(t: &Timeline) -> Vec<Hit> {
    let mut hits = vec![];
    let mut answered = false;
    let mut corrections: BTreeMap<String, String> = BTreeMap::new();
    let mut blocks: BTreeMap<String, Hit> = BTreeMap::new();
    for (i, event) in t.events.iter().enumerate() {
        match event {
            Event::Call(_) => answered = true,
            Event::Prompt {
                text: Some(text), ..
            } => {
                // Before it is cut: half a secret isn't recognised.
                let text = &*redact(text);
                // The first prompt gives the task: there is nothing to correct yet.
                if answered {
                    for sentence in sentences(text).filter(|s| corrects(s)) {
                        for subject in keys(sentence) {
                            corrections
                                .entry(subject)
                                .or_insert_with(|| sentence.to_owned());
                        }
                    }
                }
                for (subject, first, tokens) in pasted(text) {
                    blocks.entry(subject.clone()).or_insert_with(|| Hit {
                        waste: t.waste(i, tokens),
                        detail: Some(first),
                        ..Hit::new(RuleId::RepeatedContext, subject, 1, "pasted".to_owned())
                    });
                }
            }
            _ => {}
        }
    }
    hits.extend(corrections.into_iter().map(|(subject, sentence)| Hit {
        detail: Some(sentence),
        ..Hit::new(
            RuleId::RepeatedCorrection,
            subject,
            1,
            "corrected".to_owned(),
        )
    }));
    hits.extend(blocks.into_values());
    hits
}

/// The sentences of a prompt, without code blocks and quoted text.
fn sentences(text: &str) -> impl Iterator<Item = &str> {
    let mut fenced = false;
    text.lines()
        .filter(move |l| {
            let fence = l.trim_start().starts_with("```");
            fenced ^= fence;
            !fence && !fenced && !l.trim_start().starts_with(['>', '|', '#'])
        })
        .flat_map(|l| l.split_inclusive(['.', '!', '?', ';']))
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.ends_with('?'))
}

fn corrects(sentence: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(
            r"(?i)^(no|nope|wrong|stop)\b|\b(don'?t|do not|never|instead of|rather than|not supposed to|should(n'?t| not| have)|you (forgot|missed|ignored|didn'?t|did not)|i (said|told you|already)|that'?s (not|wrong))\b|\buse \S+,? not\b",
        )
        .expect("a valid pattern")
    });
    sentence.split_whitespace().count() <= MAX_WORDS && re.is_match(sentence)
}

/// Words that say nothing about what is corrected.
const COMMON: &[&str] = &[
    "a", "about", "above", "actually", "add", "after", "again", "all", "already", "also", "always",
    "am", "an", "and", "any", "are", "as", "at", "back", "be", "been", "before", "below", "but",
    "by", "can", "cannot", "cant", "change", "could", "did", "didnt", "do", "doe", "doesnt",
    "done", "dont", "each", "else", "even", "ever", "every", "first", "fix", "for", "forgot",
    "from", "get", "give", "go", "good", "had", "has", "have", "here", "how", "i", "id", "if",
    "ignore", "im", "in", "instead", "into", "is", "isnt", "it", "its", "just", "keep", "know",
    "let", "like", "look", "make", "me", "mean", "miss", "more", "must", "my", "need", "never",
    "new", "no", "nope", "not", "now", "of", "ok", "on", "one", "only", "or", "other", "our",
    "out", "over", "please", "put", "rather", "right", "said", "same", "say", "see", "should",
    "shouldnt", "so", "some", "still", "stop", "such", "suppose", "sure", "take", "than", "that",
    "the", "them", "then", "there", "these", "they", "thing", "think", "thi", "this", "those",
    "time", "to", "told", "too", "try", "under", "until", "up", "us", "use", "very", "want", "was",
    "wasnt", "way", "we", "were", "what", "when", "where", "which", "while", "why", "will", "with",
    "without", "wont", "work", "would", "wrong", "yes", "yet", "you", "your",
];

/// A rough stem, so `tests` and `testing` are `test`.
fn stem(word: &str) -> &str {
    for end in ["ing", "ed", "es", "s"] {
        if let Some(stem) = word.strip_suffix(end).filter(|s| s.len() >= 3) {
            return stem;
        }
    }
    word
}

/// The groups of words two corrections must share to be the same one: any 3 of the words that
/// matter, or 2 when one has no more than 3.
fn keys(sentence: &str) -> Vec<String> {
    let lower = sentence.to_lowercase().replace(['\'', '’'], "");
    let words: BTreeSet<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() > 1 && !COMMON.contains(w))
        .map(stem)
        .filter(|w| !COMMON.contains(w))
        .collect();
    // The longest words say most.
    let mut words: Vec<&str> = words.into_iter().collect();
    words.sort_by_key(|w| (std::cmp::Reverse(w.len()), *w));
    words.truncate(MAX_KEYS);
    words.sort_unstable();
    let mut out = vec![];
    for (a, first) in words.iter().enumerate() {
        for (b, second) in words.iter().enumerate().skip(a + 1) {
            if words.len() <= 3 {
                out.push(format!("{first} {second}"));
            }
            for third in &words[b + 1..] {
                out.push(format!("{first} {second} {third}"));
            }
        }
    }
    out
}

/// The blocks of 10 lines in a prompt: a subject for each, its first line, and the tokens up to
/// the next one kept. Of a long prompt, only some blocks are kept: the smallest hash of each few
/// in a row, so two prompts that share a longer text still keep the same ones.
fn pasted(text: &str) -> Vec<(String, String, u64)> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| l.chars().any(char::is_alphanumeric))
        .collect();
    if lines.len() < BLOCK {
        return vec![];
    }
    let hashes: Vec<String> = lines
        .windows(BLOCK)
        .map(|w| blake3::hash(w.join("\n").as_bytes()).to_hex()[..16].to_owned())
        .collect();
    let near = 1 + hashes.len() / MAX_BLOCKS;
    let mut kept: Vec<usize> = hashes
        .windows(near.min(hashes.len()))
        .enumerate()
        .filter_map(|(at, w)| Some(at + (0..w.len()).min_by_key(|&i| &w[i])?))
        .collect();
    kept.dedup();
    kept.iter()
        .enumerate()
        .map(|(n, &at)| {
            let end = kept.get(n + 1).copied().unwrap_or(at + BLOCK);
            let tokens = lines[at..end].iter().map(|l| estimate_tokens(l) + 1).sum();
            (hashes[at].clone(), lines[at].to_owned(), tokens)
        })
        .collect()
}
