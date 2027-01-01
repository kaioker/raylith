//! Linux with no graphics card (a virtual machine, a remote desktop) draws in software, and
//! Vulkan's software renderer in Mesa 23 (Ubuntu 22.04) leaves GPUI's windows blank. OpenGL's
//! shows them there and everywhere else, so without a card Raylith draws with that.
//!
//! GPUI takes Vulkan whenever there is a driver for it. So Raylith names one that doesn't
//! exist, in the variables Vulkan reads, and keeps them from what it starts.

use std::process::Command;

/// Where Vulkan's loader is told its drivers are: the name now, and the one it had before.
const DRIVERS: [&str; 2] = ["VK_DRIVER_FILES", "VK_ICD_FILENAMES"];
const NONE: &str = "/no-vulkan-for-raylith";

/// Before the first window, and before there are other threads to read the environment.
pub fn adopt() {
    if DRIVERS.iter().any(|d| std::env::var_os(d).is_some()) || has_card(&devices()) || !has_opengl() {
        return;
    }
    for d in DRIVERS {
        std::env::set_var(d, NONE);
    }
}

/// Lets what `cmd` starts have Vulkan, if it's Raylith that went without.
pub fn restore(cmd: &mut Command) {
    for d in DRIVERS {
        if std::env::var_os(d).is_some_and(|v| v == NONE) {
            cmd.env_remove(d);
        }
    }
}

/// The names in /dev and /dev/dri.
fn devices() -> Vec<String> {
    let names = |dir| std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned());
    names("/dev").chain(names("/dev/dri")).collect()
}

/// A card that draws has a render node; NVIDIA's own driver may have just its own device.
fn has_card(devices: &[String]) -> bool {
    devices.iter().any(|d| d.starts_with("renderD") || d == "nvidia0")
}

#[cfg(target_os = "linux")]
fn has_opengl() -> bool {
    // SAFETY: a valid C string; loading Mesa's library is what GPUI does next anyway
    unsafe { !libc::dlopen(c"libEGL.so.1".as_ptr(), libc::RTLD_LAZY).is_null() }
}

#[cfg(not(target_os = "linux"))]
fn has_opengl() -> bool {
    false // Macs have Metal and Windows has Direct3D
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_a_card_by_its_device() {
        let has = |names: &[&str]| has_card(&names.iter().map(|n| n.to_string()).collect::<Vec<_>>());
        assert!(has(&["null", "card0", "renderD128"]) && has(&["nvidia0", "nvidiactl"]));
        // a screen without a renderer, as virtual machines have
        assert!(!has(&["null", "card0", "fb0"]) && !has(&[]));
    }

    #[test]
    fn only_its_own_setting_is_kept_from_what_it_starts() {
        let kept = |cmd: &Command| cmd.get_envs().all(|(_, v)| v.is_some());
        let mut cmd = Command::new("true");
        std::env::set_var(DRIVERS[1], "/yours.json");
        restore(&mut cmd);
        assert!(kept(&cmd), "took away one you set");
        std::env::set_var(DRIVERS[1], NONE);
        restore(&mut cmd);
        std::env::remove_var(DRIVERS[1]);
        assert!(!kept(&cmd));
    }
}
