//! WIN-28 helpers: decode the `ProcessCommandLineInformation` (class 60) reply and cache command lines.
//!
//! The reply is a `UNICODE_STRING` header followed, in the same buffer, by the UTF-16 text. A command line
//! never changes for a live process, so it is cached by `(pid, creation_time)`; the creation time guards
//! against PID reuse.

use std::collections::HashMap;

/// Upper bound for the class-60 reply: a maximal 32,767-char command line is 65,534 bytes of UTF-16, plus
/// the `UNICODE_STRING` header (16 bytes on x64) and slack for the terminator: 64 KiB + 64.
pub(super) const MAX_COMMAND_LINE_REPLY_BYTES: usize = 64 * 1024 + 64;
/// Upper bound for cached command lines; further inserts are dropped until dead entries are evicted.
pub(super) const MAX_CACHE_ENTRIES: usize = 4096;

pub(super) fn reply_size_acceptable(bytes: usize) -> bool {
    bytes > 0 && bytes <= MAX_COMMAND_LINE_REPLY_BYTES
}

/// Decodes a `ProcessCommandLineInformation` reply. `base` is the address the buffer lives at: the kernel
/// writes a `UNICODE_STRING` whose `Buffer` points just past the header inside this same buffer. The pointer
/// is only used as an offset into `buffer` and validated; it is never dereferenced.
pub(super) fn parse_command_line_reply(buffer: &[u8], base: usize) -> Option<String> {
    const WORD: usize = std::mem::size_of::<usize>();
    const HEADER: usize = WORD * 2; // Length u16, MaximumLength u16, padding, Buffer pointer
    if buffer.len() < HEADER {
        return None;
    }
    let length = usize::from(u16::from_le_bytes([buffer[0], buffer[1]]));
    if length == 0 || length % 2 != 0 {
        return None;
    }
    let mut pointer_bytes = [0u8; WORD];
    pointer_bytes.copy_from_slice(&buffer[HEADER - WORD..HEADER]);
    let pointer = usize::from_le_bytes(pointer_bytes);
    let offset = pointer.checked_sub(base)?;
    if offset < HEADER {
        return None;
    }
    let end = offset.checked_add(length)?;
    let text = buffer.get(offset..end)?;
    let units: Vec<u16> = text
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    let command_line = String::from_utf16_lossy(&units).trim().to_string();
    (!command_line.is_empty()).then_some(command_line)
}

/// Per-process values keyed by `(pid, creation_time_100ns)`. Callers store only derived (masked) data.
pub(super) struct CommandLineCache<V> {
    entries: HashMap<(u32, String), V>,
}

impl<V> Default for CommandLineCache<V> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }
}

impl<V: Clone> CommandLineCache<V> {
    pub(super) fn get(&self, pid: u32, creation_time: &str) -> Option<V> {
        self.entries.get(&(pid, creation_time.to_string())).cloned()
    }

    pub(super) fn insert(&mut self, pid: u32, creation_time: &str, value: V) {
        if self.entries.len() >= MAX_CACHE_ENTRIES {
            return;
        }
        self.entries.insert((pid, creation_time.to_string()), value);
    }

    /// Drops entries for processes that are no longer present.
    pub(super) fn retain_live(&mut self, mut is_live: impl FnMut(u32, &str) -> bool) {
        self.entries
            .retain(|(pid, creation), _| is_live(*pid, creation));
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a class-60 style reply: header (Length, MaximumLength, pad, Buffer ptr) then the text.
    fn reply(base: usize, text: &str, length_override: Option<u16>) -> Vec<u8> {
        let units: Vec<u16> = text.encode_utf16().collect();
        let byte_len = units.len() * 2;
        let header = std::mem::size_of::<usize>() * 2;
        let mut out = vec![0u8; header + byte_len + 2];
        out[0..2].copy_from_slice(&length_override.unwrap_or(byte_len as u16).to_le_bytes());
        out[2..4].copy_from_slice(&((byte_len + 2) as u16).to_le_bytes());
        let pointer = (base + header).to_le_bytes();
        out[header - std::mem::size_of::<usize>()..header].copy_from_slice(&pointer);
        for (index, unit) in units.iter().enumerate() {
            out[header + index * 2..header + index * 2 + 2].copy_from_slice(&unit.to_le_bytes());
        }
        out
    }

    #[test]
    fn decodes_command_line_from_reply_buffer() {
        let buffer = reply(0x1000, "node.exe --flag \"a b\"", None);
        assert_eq!(
            parse_command_line_reply(&buffer, 0x1000).as_deref(),
            Some("node.exe --flag \"a b\"")
        );
    }

    #[test]
    fn trims_and_rejects_empty() {
        assert_eq!(
            parse_command_line_reply(&reply(8, "  x  ", None), 8).as_deref(),
            Some("x")
        );
        assert_eq!(parse_command_line_reply(&reply(8, "", None), 8), None);
        assert_eq!(parse_command_line_reply(&reply(8, "   ", None), 8), None);
    }

    #[test]
    fn rejects_short_or_inconsistent_buffers() {
        assert_eq!(parse_command_line_reply(&[0u8; 4], 0), None);
        // Length claims more bytes than the buffer holds.
        assert_eq!(
            parse_command_line_reply(&reply(8, "abc", Some(400)), 8),
            None
        );
        // Pointer outside the returned buffer (would be a remote address): never dereferenced.
        let mut buffer = reply(0x1000, "abc", None);
        let header = std::mem::size_of::<usize>() * 2;
        let wild = 0xdead_0000usize.to_le_bytes();
        buffer[header - std::mem::size_of::<usize>()..header].copy_from_slice(&wild);
        assert_eq!(parse_command_line_reply(&buffer, 0x1000), None);
        // Odd byte length.
        assert_eq!(parse_command_line_reply(&reply(8, "abc", Some(5)), 8), None);
    }

    #[test]
    fn size_cap_is_bounded() {
        assert_eq!(MAX_COMMAND_LINE_REPLY_BYTES, 64 * 1024 + 64);
        assert!(reply_size_acceptable(1024));
        // Maximal 32,767-char command line: UTF-16 bytes + UNICODE_STRING header + terminator.
        assert!(reply_size_acceptable(32_767 * 2 + 16 + 2));
        assert!(!reply_size_acceptable(MAX_COMMAND_LINE_REPLY_BYTES + 1));
        assert!(!reply_size_acceptable(0));
    }

    #[test]
    fn cache_hits_by_pid_and_creation_time() {
        let mut cache = CommandLineCache::<String>::default();
        cache.insert(7, "100", "a.exe".to_string());
        assert_eq!(cache.get(7, "100").as_deref(), Some("a.exe"));
        // PID reuse with another creation time must miss.
        assert_eq!(cache.get(7, "200"), None);
        assert_eq!(cache.get(8, "100"), None);
    }

    #[test]
    fn cache_evicts_dead_processes() {
        let mut cache = CommandLineCache::<String>::default();
        cache.insert(1, "1", "a".into());
        cache.insert(2, "2", "b".into());
        cache.retain_live(|pid, creation| pid == 2 && creation == "2");
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.get(2, "2").as_deref(), Some("b"));
    }

    #[test]
    fn cache_is_bounded() {
        let mut cache = CommandLineCache::<String>::default();
        for pid in 0..(MAX_CACHE_ENTRIES as u32 + 50) {
            cache.insert(pid, "1", "x".into());
        }
        assert!(cache.len() <= MAX_CACHE_ENTRIES);
    }
}
