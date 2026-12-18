#![cfg(all(target_os = "macos", feature = "snd"))]
#![allow(dead_code)]
// Exercise the actual capture scheduler without TCC, a microphone, or stale upstream tests.
mod audio_backends {
    mod capture {
        include!("../src/virtio/snd/audio_backends/capture.rs");
    }
}
