#![cfg(all(target_os = "macos", feature = "snd"))]
#![allow(dead_code)]
// A control request blocked in a host step is reported while still blocked, once, with
// the step; a completed slow one names its slowest step; fast ones log nothing.
mod audio_backends {
    mod control_watchdog {
        include!("../src/virtio/snd/audio_backends/control_watchdog.rs");
    }
}
