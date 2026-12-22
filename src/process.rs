// SPDX-License-Identifier: GPL-3.0-or-later

//! Running other programs.

use std::{ffi::OsStr, time::Duration};

use gtk::{gio, glib};

/// Runs the program, whose name is the first argument, and waits until it ends. Fails also if it
/// has not ended in `limit`.
pub async fn run(arguments: &[&OsStr], limit: Duration) -> Result<(), glib::Error> {
    let flags = gio::SubprocessFlags::STDOUT_SILENCE | gio::SubprocessFlags::STDERR_SILENCE;
    let process = gio::Subprocess::newv(arguments, flags)?;
    match glib::future_with_timeout(limit, process.wait_check_future()).await {
        Ok(result) => result,
        Err(_) => {
            process.force_exit();
            Err(glib::Error::new(gio::IOErrorEnum::TimedOut, "timed out"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_does_not_run_for_too_long() {
        let context = glib::MainContext::new();
        let run = |command: &str, limit| {
            let arguments = ["sh", "-c", command].map(OsStr::new);
            context
                .with_thread_default(|| context.block_on(run(&arguments, limit)))
                .unwrap()
        };
        assert!(run("true", Duration::from_secs(10)).is_ok());
        assert!(run("false", Duration::from_secs(10)).is_err());
        let error = run("sleep 10", Duration::from_millis(100)).unwrap_err();
        assert!(error.matches(gio::IOErrorEnum::TimedOut));
    }
}
