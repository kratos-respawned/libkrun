// Manos Pitsidianakis <manos.pitsidianakis@linaro.org>
// SPDX-License-Identifier: Apache-2.0 or BSD-3-Clause

#[cfg(target_os = "macos")]
mod capture;
#[cfg(target_os = "macos")]
mod channel_layout;
#[cfg(target_os = "macos")]
mod control_watchdog;
#[cfg(target_os = "macos")]
mod coreaudio;
#[cfg(target_os = "linux")]
mod pipewire;

use std::sync::{Arc, RwLock};

#[cfg(target_os = "macos")]
use self::coreaudio::CoreAudioBackend;
#[cfg(target_os = "macos")]
pub use self::coreaudio::{output_device_exists, playback_maps};
#[cfg(target_os = "linux")]
use self::pipewire::PwBackend;
use super::{stream::Stream, BackendType, Result, SndControl, VirtioSndPcmSetParams};

/// Process-wide (one virtio-snd device per VM process): logs a control request still
/// running past the guest's timeout, naming the host step it is in (STEAMAC-DA).
#[cfg(target_os = "macos")]
static CONTROL_WATCHDOG: std::sync::LazyLock<Option<control_watchdog::ControlWatchdog>> =
    std::sync::LazyLock::new(|| {
        control_watchdog::ControlWatchdog::new(control_watchdog::STUCK_AFTER, |m| {
            log::warn!("{m}")
        })
        .map_err(|err| log::warn!("snd: control watchdog unavailable: {err}"))
        .ok()
    });

/// Marks one control request in flight until dropped.
pub(super) struct ControlRequest(());

impl ControlRequest {
    pub(super) fn begin(_what: &'static str) -> Self {
        #[cfg(target_os = "macos")]
        if let Some(dog) = CONTROL_WATCHDOG.as_ref() {
            dog.begin(_what);
        }
        Self(())
    }
}

impl Drop for ControlRequest {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        if let Some(dog) = CONTROL_WATCHDOG.as_ref() {
            dog.end();
        }
    }
}

/// Names the host step the current control request is in.
#[cfg(target_os = "macos")]
fn control_stage(stage: &'static str) {
    if let Some(dog) = CONTROL_WATCHDOG.as_ref() {
        dog.stage(stage);
    }
}

pub trait AudioBackend {
    fn write(&self, stream_id: u32) -> Result<()>;

    #[allow(dead_code)]
    fn read(&self, stream_id: u32) -> Result<()>;

    fn set_parameters(&self, _stream_id: u32, _: VirtioSndPcmSetParams) -> Result<()> {
        Ok(())
    }

    fn prepare(&self, _stream_id: u32) -> Result<()> {
        Ok(())
    }

    fn release(&self, _stream_id: u32) -> Result<()> {
        Ok(())
    }

    fn start(&self, _stream_id: u32) -> Result<()> {
        Ok(())
    }

    fn stop(&self, _stream_id: u32) -> Result<()> {
        Ok(())
    }

    #[cfg(test)]
    fn as_any(&self) -> &dyn std::any::Any;
}

pub fn alloc_audio_backend(
    backend: BackendType,
    streams: Arc<RwLock<Vec<Stream>>>,
    #[cfg_attr(not(target_os = "macos"), allow(unused_variables))] control: Arc<SndControl>,
) -> Result<Box<dyn AudioBackend + Send + Sync>> {
    log::trace!("allocating audio backend {backend:?}");
    match backend {
        #[cfg(target_os = "linux")]
        BackendType::Pipewire => Ok(Box::new(PwBackend::new(streams))),
        #[cfg(target_os = "macos")]
        BackendType::CoreAudio => Ok(Box::new(CoreAudioBackend::new(streams, control)?)),
    }
}

#[cfg(test)]
mod tests {
    use std::any::TypeId;

    use super::*;

    #[test]
    fn test_alloc_audio_backend() {
        crate::init_logger();
        {
            let v = BackendType::Null;
            let value = alloc_audio_backend(v, Default::default()).unwrap();
            assert_eq!(TypeId::of::<NullBackend>(), value.as_any().type_id());
        }
        #[cfg(all(feature = "pw-backend", target_env = "gnu"))]
        {
            use pipewire::{test_utils::PipewireTestHarness, *};

            let _test_harness = PipewireTestHarness::new();
            let v = BackendType::Pipewire;
            let value = alloc_audio_backend(v, Default::default()).unwrap();
            assert_eq!(TypeId::of::<PwBackend>(), value.as_any().type_id());
        }
        #[cfg(all(feature = "alsa-backend", target_env = "gnu"))]
        {
            let v = BackendType::Alsa;
            let value = alloc_audio_backend(v, Default::default()).unwrap();
            assert_eq!(TypeId::of::<AlsaBackend>(), value.as_any().type_id());
        }
    }
}
