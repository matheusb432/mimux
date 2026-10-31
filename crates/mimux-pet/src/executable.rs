//! Starting this program again, as a panel or a detached pet.

use std::{os::unix::process::CommandExt, process::Command};

/// The kernel's link to the image this process runs. Installing an update replaces the file under
/// a running pet, after which `std::env::current_exe` names a deleted file; this link still starts
/// the running image, so every panel also speaks its pet's protocol.
const RUNNING_IMAGE_PATH: &str = "/proc/self/exe";
const PROGRAM_NAME: &str = "mimux-pet";

/// A command that runs this process's own image, named `mimux-pet` in process listings.
pub fn command() -> Command {
    let mut command = Command::new(RUNNING_IMAGE_PATH);
    command.arg0(PROGRAM_NAME);
    command
}
