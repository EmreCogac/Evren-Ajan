//! Windows refuses to open, replace or delete a file while another program, such
//! as a virus scanner or a search indexer, holds it without sharing that access.
//! Such a hold usually ends within moments, so the refused call is made again.

use std::io;

/// Pauses in milliseconds, a little under a second in total.
#[cfg(windows)]
const PAUSES: [u64; 7] = [10, 20, 40, 80, 160, 320, 320];

/// Runs `operation` again while Windows reports that the file is in use. Any
/// other error, and the last one when the pauses are used up, is returned as is.
///
/// `operation` must change nothing when it fails.
#[cfg(windows)]
pub(crate) fn while_in_use<T>(mut operation: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    use std::{thread, time::Duration};

    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_SHARING_VIOLATION: i32 = 32;

    for pause in PAUSES {
        match operation() {
            // Replacing a file that is open without delete sharing is reported
            // as "access denied", not as a sharing violation.
            Err(error)
                if matches!(
                    error.raw_os_error(),
                    Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION)
                ) =>
            {
                #[cfg(test)]
                testing::pausing();
                thread::sleep(Duration::from_millis(pause));
            }
            result => return result,
        }
    }
    operation()
}

#[cfg(not(windows))]
pub(crate) fn while_in_use<T>(mut operation: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    operation()
}

/// Lets a test act between two attempts, so that it needs no timing.
#[cfg(all(test, windows))]
pub(crate) mod testing {
    use std::{
        cell::RefCell,
        fs::{File, OpenOptions},
        os::windows::fs::OpenOptionsExt,
        path::Path,
        rc::Rc,
    };

    type Hook = Box<dyn FnMut()>;

    thread_local! {
        static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
    }

    pub(super) fn reset() {
        HOOK.set(None);
    }

    pub(super) fn pausing() {
        HOOK.with_borrow_mut(|hook| {
            if let Some(hook) = hook {
                hook();
            }
        });
    }

    pub(crate) const SHARE_NOTHING: u32 = 0;
    pub(crate) const SHARE_READ_WRITE: u32 = 3;

    /// A file held open by "another program".
    pub(crate) struct Held(Rc<RefCell<Option<File>>>);

    impl Held {
        pub(crate) fn open(path: &Path, share: u32) -> Self {
            let file = OpenOptions::new()
                .read(true)
                .share_mode(share)
                .open(path)
                .unwrap();
            HOOK.set(None);
            Self(Rc::new(RefCell::new(Some(file))))
        }

        /// Closes the file at the first pause of this thread.
        pub(crate) fn release_on_first_pause(path: &Path, share: u32) -> Self {
            let held = Self::open(path, share);
            let file = held.0.clone();
            HOOK.set(Some(Box::new(move || drop(file.borrow_mut().take()))));
            held
        }

        pub(crate) fn released(&self) -> bool {
            self.0.borrow().is_none()
        }
    }

    impl Drop for Held {
        fn drop(&mut self) {
            HOOK.set(None);
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use std::io;

    use super::*;

    /// How often an operation that keeps failing with `code` is asked.
    fn attempts(code: i32) -> usize {
        let mut attempts = 0;
        let error = while_in_use(|| {
            attempts += 1;
            Err::<(), _>(io::Error::from_raw_os_error(code))
        })
        .unwrap_err();
        assert_eq!(error.raw_os_error(), Some(code));
        attempts
    }

    #[test]
    fn only_a_file_in_use_is_asked_again_and_not_for_ever() {
        testing::reset();
        for code in [5, 32] {
            assert_eq!(attempts(code), PAUSES.len() + 1);
        }
        // Not found, lock violation, disk full.
        for code in [2, 33, 112] {
            assert_eq!(attempts(code), 1);
        }
    }
}
