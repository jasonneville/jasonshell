//! Quick Commands declared inputs (D8): exact secret values are replaced with `[secret]` in streamed output and
//! again in saved history. Best effort by design: an encoded or transformed echo defeats exact matching.
//!
//! The masker is pure. `push`/`finish` handle a stream split into chunks by holding back only a suffix that could
//! still become a secret; `mask` is the stateless form used for saved text.

use crate::settings::QuickCommandRunHistoryEntry;
use std::sync::Arc;
use zeroize::Zeroizing;

/// Secrets shorter than this are not masked: they would blank ordinary words.
const MIN_SECRET_CHARS: usize = 4;
const REPLACEMENT: &str = "[secret]";

pub(crate) struct SecretMasker {
    /// Longest first, so the longest match wins.
    secrets: Arc<Vec<Zeroizing<String>>>,
    /// A trailing partial match carried to the next chunk.
    held: Zeroizing<String>,
}

impl Default for SecretMasker {
    fn default() -> Self {
        Self::new(&[])
    }
}

impl std::fmt::Debug for SecretMasker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SecretMasker")
            .field("secrets", &self.secrets.len())
            .finish()
    }
}

enum Step {
    /// The rest of the text is a proper prefix of a secret: wait for more input.
    Hold,
    /// A secret of this many bytes starts here.
    Match(usize),
    Plain,
}

impl SecretMasker {
    pub(crate) fn new(secrets: &[String]) -> Self {
        let mut kept: Vec<Zeroizing<String>> = secrets
            .iter()
            .filter(|value| value.chars().count() >= MIN_SECRET_CHARS)
            .map(|value| Zeroizing::new(value.clone()))
            .collect();
        kept.sort_by(|left, right| {
            right
                .len()
                .cmp(&left.len())
                .then_with(|| left.as_str().cmp(right.as_str()))
        });
        kept.dedup_by(|left, right| left.as_str() == right.as_str());
        Self {
            secrets: Arc::new(kept),
            held: Zeroizing::new(String::new()),
        }
    }

    /// Moves the streaming state (the held-back tail) out into a masker that shares the secrets, so a chunk can be
    /// pushed without holding the run table's lock. The original keeps the secrets for the stateless `mask`.
    pub(crate) fn detach(&mut self) -> SecretMasker {
        SecretMasker {
            secrets: Arc::clone(&self.secrets),
            held: Zeroizing::new(std::mem::take(&mut *self.held)),
        }
    }

    /// Puts the streaming state of a detached masker back.
    pub(crate) fn reattach(&mut self, detached: SecretMasker) {
        self.held = detached.held;
    }

    /// Like `mask`, for output cut by a size limit: a trailing partial secret (4 or more characters, a proper
    /// prefix of a secret) cannot be told from ordinary text, so it is hidden too.
    pub(crate) fn mask_truncated(&self, text: &str) -> String {
        let masked = self.mask(text);
        if self.secrets.is_empty() {
            return masked;
        }
        let starts: Vec<usize> = masked.char_indices().map(|(index, _)| index).collect();
        let longest = self
            .secrets
            .iter()
            .map(|secret| secret.chars().count())
            .max()
            .unwrap_or(0);
        let from = starts.len().saturating_sub(longest.saturating_sub(1));
        for &start in &starts[from..] {
            let tail = &masked[start..];
            if tail.chars().count() >= MIN_SECRET_CHARS
                && self
                    .secrets
                    .iter()
                    .any(|secret| secret.len() > tail.len() && secret.starts_with(tail))
            {
                return format!("{}{REPLACEMENT}", &masked[..start]);
            }
        }
        masked
    }

    /// Whether any secret is registered (a masker without secrets is transparent).
    pub(crate) fn is_active(&self) -> bool {
        !self.secrets.is_empty()
    }

    fn step(&self, rest: &str, allow_hold: bool) -> Step {
        if allow_hold
            && self
                .secrets
                .iter()
                .any(|secret| secret.len() > rest.len() && secret.starts_with(rest))
        {
            return Step::Hold;
        }
        match self
            .secrets
            .iter()
            .find(|secret| rest.starts_with(secret.as_str()))
        {
            Some(secret) => Step::Match(secret.len()),
            None => Step::Plain,
        }
    }

    fn scan(&self, text: &str, allow_hold: bool) -> (String, usize) {
        let mut out = String::with_capacity(text.len());
        let mut index = 0;
        while index < text.len() {
            match self.step(&text[index..], allow_hold) {
                Step::Hold => return (out, index),
                Step::Match(len) => {
                    out.push_str(REPLACEMENT);
                    index += len;
                }
                Step::Plain => {
                    let ch = text[index..].chars().next().unwrap_or_default();
                    out.push(ch);
                    index += ch.len_utf8().max(1);
                }
            }
        }
        (out, text.len())
    }

    /// Masks the next chunk of a stream. A suffix that could still grow into a secret is held back and comes out
    /// (masked or unchanged) with a later chunk or `finish`.
    pub(crate) fn push(&mut self, chunk: &str) -> String {
        if self.secrets.is_empty() {
            return chunk.to_string();
        }
        // Sized up front so building the buffer never reallocates (a realloc would free an unwiped copy).
        let mut buffer = Zeroizing::new(String::with_capacity(self.held.len() + chunk.len()));
        buffer.push_str(&self.held);
        buffer.push_str(chunk);
        zeroize::Zeroize::zeroize(&mut *self.held);
        let (out, consumed) = self.scan(&buffer, true);
        *self.held = buffer[consumed..].to_string();
        out
    }

    /// Flushes what `push` held back. At end of stream nothing can extend it: a complete secret (one that was
    /// only held because a longer secret shares its prefix) is masked, a mere partial match is plain text.
    pub(crate) fn finish(&mut self) -> String {
        let held = Zeroizing::new(std::mem::take(&mut *self.held));
        self.scan(&held, false).0
    }

    /// Stateless masking of complete text (saved history).
    pub(crate) fn mask(&self, text: &str) -> String {
        if self.secrets.is_empty() {
            return text.to_string();
        }
        self.scan(text, false).0
    }
}

/// Masks every text field of a history entry before it is persisted or emitted.
pub(crate) fn mask_history_entry(
    mut entry: QuickCommandRunHistoryEntry,
    masker: &SecretMasker,
) -> QuickCommandRunHistoryEntry {
    if masker.secrets.is_empty() {
        return entry;
    }
    // Output cut at the size limit may end inside an echoed secret: mask before the cut shows its prefix.
    entry.stdout = if entry.stdout_truncated {
        masker.mask_truncated(&entry.stdout)
    } else {
        masker.mask(&entry.stdout)
    };
    entry.stderr = if entry.stderr_truncated {
        masker.mask_truncated(&entry.stderr)
    } else {
        masker.mask(&entry.stderr)
    };
    for line in &mut entry.transcript {
        line.body = masker.mask(&line.body);
        if let Some(prompt) = line.prompt.as_mut() {
            *prompt = masker.mask(prompt);
        }
    }
    entry
}
