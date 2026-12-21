// SPDX-License-Identifier: GPL-3.0-or-later

//! Giving memory back to the system.

/// Gives the memory that is free back to the system. The allocator would keep it otherwise, in
/// case it is needed again, and after something big, such as a long list of files, Beam would stay
/// big for good.
pub fn release() {
    // SAFETY: it can be called at any time, from any thread.
    unsafe { libc::malloc_trim(0) };
}
