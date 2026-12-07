//! Std-only request-id bookkeeping for the task preview (H4).
//!
//! The renderer no longer pays an IPC round trip to allocate an id: a show or hide that omits its
//! id is assigned the next one here, synchronously at command entry, so ids follow arrival order.
//! Supplied ids keep the older "newest wins" rule.
#![allow(dead_code)]

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct RequestIds {
    latest: u64,
    allocated: u64,
}

/// Outcome of claiming a show/hide: the id that was used and whether it is now the newest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Claim {
    pub id: u64,
    pub accepted: bool,
}

impl RequestIds {
    pub fn new(latest: u64) -> Self {
        Self {
            latest,
            allocated: latest,
        }
    }

    pub fn latest(&self) -> u64 {
        self.latest
    }

    /// `max(allocated, latest) + 1`; never hands out the same id twice.
    pub fn allocate(&mut self) -> u64 {
        self.allocated = self.allocated.max(self.latest).saturating_add(1);
        self.allocated
    }

    pub fn begin_show(&mut self, supplied: Option<u64>) -> Claim {
        self.claim(supplied)
    }

    /// An omitted id hides unconditionally: a freshly allocated id is always the newest.
    pub fn begin_hide(&mut self, supplied: Option<u64>) -> Claim {
        self.claim(supplied)
    }

    pub fn is_current(&self, id: u64) -> bool {
        self.latest == id
    }

    fn claim(&mut self, supplied: Option<u64>) -> Claim {
        let id = supplied.unwrap_or_else(|| self.allocate());
        let accepted = id > self.latest;
        if accepted {
            self.latest = id;
        }
        Claim { id, accepted }
    }
}
