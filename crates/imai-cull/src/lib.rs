// SPDX-FileCopyrightText: 2026 Varun Marimuthu
// SPDX-License-Identifier: GPL-3.0-or-later

//! Culling decisions, and the guarded writer.
//!
//! Every file Imai writes goes through [`GuardedWriter`]. It is built from an input root (the
//! folder or card being culled, only ever read) and an output root, and it refuses any write
//! that would land in the input, outside the output, or on top of an existing file. Writes go
//! to a temporary name, are flushed to disk, then renamed into place.

#![forbid(unsafe_code)]

pub mod backup;
pub mod book;
mod folders;
pub mod import;
pub mod ledger;
pub mod save;
pub mod scorecard;
pub mod space;
pub mod worker;
pub mod writer;
pub mod xmp;

pub use save::{Job, SaveReport, save_keepers};
pub use writer::{Begun, CopyReceipt, CopyStatus, CullError, GuardedWriter, PendingCopy, Verified};
