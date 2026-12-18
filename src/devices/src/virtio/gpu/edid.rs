// Copyright 2022 The ChromiumOS Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.

//! Implementation of the EDID specification provided by software.
//! EDID spec: <https://glenwing.github.io/docs/VESA-EEDID-A2.pdf>

//! This module is used to create the Extended Display Identification Data (EDID), which will be
//! exposed to the guest system.
//!
//! We ignore most of the spec, the point here being for us to provide enough for graphics to work
//! and to allow us to configure the resolution and refresh rate (via the preferred timing mode
//! pixel clock).
//!
//! The EDID spec defines a number of methods to provide mode information, but in priority order the
//! "detailed" timing information is first, so we provide a single block of detailed timing
//! information and no other form of timing information.
//!
use super::display::{EdidParams, PhysicalSize};

const EDID_DATA_LENGTH: usize = 128;
const DISPLAYID_EXTENSION_TAG: u8 = 0x70;
const DEFAULT_HORIZONTAL_BLANKING: u16 = 560;
const DEFAULT_VERTICAL_BLANKING: u16 = 50;
const DEFAULT_HORIZONTAL_FRONT_PORCH: u16 = 64;
const DEFAULT_VERTICAL_FRONT_PORCH: u16 = 1;
const DEFAULT_HORIZONTAL_SYNC_PULSE: u16 = 192;
const DEFAULT_VERTICAL_SYNC_PULSE: u16 = 3;
// CVT reduced blanking, for modes whose pixel clock does not fit otherwise.
const REDUCED_HORIZONTAL_BLANKING: u16 = 160;
const REDUCED_HORIZONTAL_FRONT_PORCH: u16 = 48;
const REDUCED_HORIZONTAL_SYNC_PULSE: u16 = 32;
// Largest pixel clock (10 kHz units) the detailed timing holds, rounded down to 100 kHz.
const MAX_PIXEL_CLOCK: u64 = 65530;
// Largest width or height the detailed timing holds (12-bit fields).
const MAX_DTD_DIMENSION: u32 = 4095;
const MILLIMETERS_PER_INCH: f32 = 25.4;

#[derive(Copy, Clone)]
pub struct EdidInfo {
    width: u32,
    height: u32,
    refresh_rate: u32,
    horizontal_blanking: u16,
    vertical_blanking: u16,
    horizontal_front: u16,
    vertical_front: u16,
    horizontal_sync: u16,
    vertical_sync: u16,
    width_millimeters: u16,
    height_millimeters: u16,
}

impl EdidInfo {
    /// Only width, height and refresh rate are required for the graphics stack to work, so instead
    /// of pulling actual numbers from the system, we just use some typical values to populate other
    /// fields for now.
    pub fn new(width: u32, height: u32, params: &EdidParams) -> Self {
        let (width_millimeters, height_millimeters) = match params.physical_size {
            PhysicalSize::Dpi(dpi) => (
                ((width as f32 / dpi as f32) * MILLIMETERS_PER_INCH) as u16,
                ((height as f32 / dpi as f32) * MILLIMETERS_PER_INCH) as u16,
            ),
            PhysicalSize::DimensionsMillimeters(width, height) => (width, height),
        };

        let mut info = Self {
            width,
            height,
            refresh_rate: params.refresh_rate,
            horizontal_blanking: DEFAULT_HORIZONTAL_BLANKING,
            vertical_blanking: DEFAULT_VERTICAL_BLANKING,
            horizontal_front: DEFAULT_HORIZONTAL_FRONT_PORCH,
            vertical_front: DEFAULT_VERTICAL_FRONT_PORCH,
            horizontal_sync: DEFAULT_HORIZONTAL_SYNC_PULSE,
            vertical_sync: DEFAULT_VERTICAL_SYNC_PULSE,
            width_millimeters,
            height_millimeters,
        };
        // The pixel clock field is 16 bits of 10 kHz. Modes that do not fit with
        // the default blanking get CVT reduced blanking (160 pixels).
        if info.wanted_pixel_clock() > MAX_PIXEL_CLOCK {
            info.horizontal_blanking = REDUCED_HORIZONTAL_BLANKING;
            info.horizontal_front = REDUCED_HORIZONTAL_FRONT_PORCH;
            info.horizontal_sync = REDUCED_HORIZONTAL_SYNC_PULSE;
        }
        info
    }

    /// Pixel clock in 10 kHz units for the refresh rate, rounded to 100 kHz.
    fn wanted_pixel_clock(&self) -> u64 {
        let htotal = u64::from(self.width) + u64::from(self.horizontal_blanking);
        let vtotal = u64::from(self.height) + u64::from(self.vertical_blanking);
        let clock = u64::from(self.refresh_rate) * htotal * vtotal / 10000;
        (clock + 5) / 10 * 10
    }

    /// The legacy base-EDID clock, clamped to its 16-bit field. Base-only readers
    /// see a lower refresh for modes that exceed it even with reduced blanking;
    /// the DisplayID extension advertises the requested high-refresh timing.
    fn pixel_clock(&self) -> u16 {
        self.wanted_pixel_clock().min(MAX_PIXEL_CLOCK) as u16
    }

    /// The mode the base EDID's detailed timing describes. A side above its 12-bit
    /// fields gets the largest mode with the same aspect ratio that fits; the
    /// DisplayID extension advertises the requested size.
    fn legacy_mode(&self) -> Self {
        let long = self.width.max(self.height);
        if long <= MAX_DTD_DIMENSION {
            return *self;
        }
        let fit =
            |v: u32| (u64::from(v) * u64::from(MAX_DTD_DIMENSION) / u64::from(long)).max(1) as u32;
        Self {
            width: fit(self.width),
            height: fit(self.height),
            ..*self
        }
    }

    pub fn width_centimeters(&self) -> u8 {
        (self.width_millimeters / 10).min(u8::MAX.into()) as u8
    }

    pub fn height_centimeters(&self) -> u8 {
        (self.height_millimeters / 10).min(u8::MAX.into()) as u8
    }

    pub fn bytes(self) -> Box<[u8]> {
        let legacy = self.legacy_mode();
        let extended = self.wanted_pixel_clock() > MAX_PIXEL_CLOCK
            || legacy.width != self.width
            || legacy.height != self.height;
        let length = EDID_DATA_LENGTH * if extended { 2 } else { 1 };
        let mut edid_box: Box<[u8]> = vec![0; length].into_boxed_slice();
        let edid = &mut edid_box[..];

        populate_header(edid);
        populate_edid_version(edid);
        populate_size(edid, &self);
        populate_standard_timings(edid, &legacy);

        // 4 available descriptor blocks
        let block0 = &mut edid[54..72];
        populate_detailed_timing(block0, &legacy);

        let block1 = &mut edid[72..90];
        populate_display_name(block1);

        if extended {
            edid[126] = 1;
        }
        calculate_checksum(&mut edid[..EDID_DATA_LENGTH]);

        if extended {
            populate_displayid_extension(&mut edid[EDID_DATA_LENGTH..], &self);
        }

        edid_box
    }
}

// DisplayID 1.3 Type I timing, adapted from ChromiumOS crosvm.
// Unlike the base EDID DTD, this supports a 24-bit pixel clock and 16-bit sizes.
fn populate_displayid_extension(ext: &mut [u8], info: &EdidInfo) {
    assert_eq!(ext.len(), EDID_DATA_LENGTH);

    ext[0] = DISPLAYID_EXTENSION_TAG;
    // Version, payload size, standalone display product type, extension count.
    ext[1..5].copy_from_slice(&[0x13, 38, 3, 0]);
    populate_displayid_parameters(&mut ext[5..20], info);
    // Type I timing block: tag, revision, payload length.
    ext[20..23].copy_from_slice(&[3, 0, 20]);
    let timing = &mut ext[23..43];

    // Pixel clock in 10 kHz units minus one, stored as 24-bit little-endian.
    let clock = info.wanted_pixel_clock().saturating_sub(1).min(0x00ff_ffff) as u32;
    timing[0..3].copy_from_slice(&clock.to_le_bytes()[..3]);
    timing[3] = 0x88; // Preferred progressive timing.

    // DisplayID Type I dimensions are stored minus one.
    let encoded = |value: u32| (value.saturating_sub(1) as u16).to_le_bytes();

    timing[4..6].copy_from_slice(&encoded(info.width));
    timing[6..8].copy_from_slice(&encoded(info.horizontal_blanking as u32));
    timing[8..10].copy_from_slice(&encoded(info.horizontal_front as u32));
    timing[10..12].copy_from_slice(&encoded(info.horizontal_sync as u32));

    timing[12..14].copy_from_slice(&encoded(info.height));
    timing[14..16].copy_from_slice(&encoded(info.vertical_blanking as u32));
    timing[16..18].copy_from_slice(&encoded(info.vertical_front as u32));
    timing[18..20].copy_from_slice(&encoded(info.vertical_sync as u32));

    // DisplayID internal checksum, excluding extension tag.
    let sum = ext[1..43]
        .iter()
        .fold(0u8, |sum, &byte| sum.wrapping_add(byte));
    ext[43] = sum.wrapping_neg();

    // Standard EDID extension block checksum.
    calculate_checksum(ext);
}

// DisplayID 1.3 Display Parameters (tag 0x01, revision 0, 12-byte payload).
// These dimensions are direct values, NOT the Type I timing's value-minus-one.
fn populate_displayid_parameters(block: &mut [u8], info: &EdidInfo) {
    assert_eq!(block.len(), 15);
    block[..3].copy_from_slice(&[1, 0, 12]);

    // EdidInfo holds whole millimetres supplied by the caller or derived from
    // configured DPI. They describe the virtual display, not a measured host panel.
    // Widen before converting to 0.1 mm; zero means unspecified in this block.
    let (width_mm, height_mm) = displayid_dimensions(
        u32::from(info.width_millimeters) * 10,
        u32::from(info.height_millimeters) * 10,
    );
    block[3..5].copy_from_slice(&width_mm.to_le_bytes());
    block[5..7].copy_from_slice(&height_mm.to_le_bytes());
    let (width, height) = displayid_dimensions(info.width, info.height);
    block[7..9].copy_from_slice(&width.to_le_bytes());
    block[9..11].copy_from_slice(&height.to_le_bytes());
    block[11] = 0; // No fixed format/timing, audio-on-video or power features claimed.
    block[12] = 0xff; // Gamma unspecified.
    block[13] = if width_mm != 0 {
        displayid_aspect_ratio(u32::from(width_mm), u32::from(height_mm))
    } else {
        displayid_aspect_ratio(info.width, info.height)
    };
    block[14] = 0x77; // Virtual scanout: 8 bpc native and overall (stored minus one).
}

// Keep a dimension pair coherent. Do not wrap, clamp sizes or invent one axis
// when either is zero or cannot fit: both fields become unspecified instead.
fn displayid_dimensions(width: u32, height: u32) -> (u16, u16) {
    match (u16::try_from(width), u16::try_from(height)) {
        (Ok(w), Ok(h)) if w != 0 && h != 0 => (w, h),
        _ => (0, 0),
    }
}

// The aspect field has no unspecified sentinel: it encodes 1.00 + byte / 100.
// Normalize portrait ratios to long/short, round to hundredths and explicitly
// saturate at 3.55. This is lossy metadata for extreme ratios; timing is unchanged.
// With no usable ratio, use the valid 1:1 fallback, not an invented sentinel.
fn displayid_aspect_ratio(width: u32, height: u32) -> u8 {
    let long = u64::from(width.max(height));
    let short = u64::from(width.min(height));
    if short == 0 {
        return 0;
    }
    (((long - short) * 100 + short / 2) / short).min(u64::from(u8::MAX)) as u8
}

fn populate_display_name(edid_block: &mut [u8]) {
    // Display Product Name String Descriptor Tag
    edid_block[0..5].clone_from_slice(&[0x00, 0x00, 0x00, 0xFC, 0x00]);
    // This should to be padded to 13 bytes, see Section 3.10.3.4
    let product_name: &[u8; 13] = b"krun-display\n";
    edid_block[5..].clone_from_slice(product_name);
}

fn populate_detailed_timing(edid_block: &mut [u8], info: &EdidInfo) {
    assert_eq!(edid_block.len(), 18);

    // Detailed timings
    //
    // 18 Byte Descriptors - 72 Bytes
    // The 72 bytes in this section are divided into four data fields. Each of the four data fields
    // are 18 bytes in length. These 18 byte data fields shall contain either detailed timing data
    // as described in Section 3.10.2 or other types of data as described in Section 3.10.3. The
    // addresses and the contents of the four 18 byte descriptors are shown in Table 3.20.
    //
    // We leave the bottom 6 bytes of this block purposefully empty.
    let horizontal_blanking_lsb: u8 = (info.horizontal_blanking & 0xFF) as u8;
    let horizontal_blanking_msb: u8 = ((info.horizontal_blanking >> 8) & 0x0F) as u8;

    let vertical_blanking_lsb: u8 = (info.vertical_blanking & 0xFF) as u8;
    let vertical_blanking_msb: u8 = ((info.vertical_blanking >> 8) & 0x0F) as u8;

    // The pixel clock is what controls the refresh timing information.
    //
    // The formula for getting refresh rate out of this value is:
    //   refresh_rate = clk * 10000 / (htotal * vtotal)
    // Solving for clk:
    //   clk = (refresh_rate * htotal * votal) / 10000
    //
    // where:
    //   clk - The setting here
    //   vtotal - Total lines
    //   htotal - Total pixels per line
    //
    // Value here is pixel clock + 10,000, in 10khz steps.
    //
    // Pseudocode of kernel logic for vrefresh:
    //    vtotal := mode->vtotal;
    //    calc_val := (clock * 1000) / htotal
    //    refresh := (calc_val + vtotal / 2) / vtotal
    //    if flags & INTERLACE: refresh *= 2
    //    if flags & DBLSCAN: refresh /= 2
    //    if vscan > 1: refresh /= vscan
    //
    let clock = info.pixel_clock();
    edid_block[0..2].copy_from_slice(&clock.to_le_bytes());

    let width_lsb: u8 = (info.width & 0xFF) as u8;
    let width_msb: u8 = ((info.width >> 8) & 0x0F) as u8;

    // Horizointal Addressable Video in pixels.
    edid_block[2] = width_lsb;
    // Horizontal blanking in pixels.
    edid_block[3] = horizontal_blanking_lsb;
    // Upper bits of the two above vals.
    edid_block[4] = horizontal_blanking_msb | (width_msb << 4);

    let vertical_active: u32 = info.height;
    let vertical_active_lsb: u8 = (vertical_active & 0xFF) as u8;
    let vertical_active_msb: u8 = ((vertical_active >> 8) & 0x0F) as u8;

    // Vertical addressable video in *lines*
    edid_block[5] = vertical_active_lsb;
    // Vertical blanking in lines
    edid_block[6] = vertical_blanking_lsb;
    // Sigbits of the above.
    edid_block[7] = vertical_blanking_msb | (vertical_active_msb << 4);

    let horizontal_front_lsb: u8 = (info.horizontal_front & 0xFF) as u8; // least sig 8 bits
    let horizontal_front_msb: u8 = ((info.horizontal_front >> 8) & 0x03) as u8; // most sig 2 bits
    let horizontal_sync_lsb: u8 = (info.horizontal_sync & 0xFF) as u8; // least sig 8 bits
    let horizontal_sync_msb: u8 = ((info.horizontal_sync >> 8) & 0x03) as u8; // most sig 2 bits

    let vertical_front_lsb: u8 = (info.vertical_front & 0x0F) as u8; // least sig 4 bits
    let vertical_front_msb: u8 = ((info.vertical_front >> 8) & 0x0F) as u8; // most sig 2 bits
    let vertical_sync_lsb: u8 = (info.vertical_sync & 0xFF) as u8; // least sig 4 bits
    let vertical_sync_msb: u8 = ((info.vertical_sync >> 8) & 0x0F) as u8; // most sig 2 bits

    // Horizontal front porch in pixels.
    edid_block[8] = horizontal_front_lsb;
    // Horizontal sync pulse width in pixels.
    edid_block[9] = horizontal_sync_lsb;
    // LSB of vertical front porch and sync pulse
    edid_block[10] = vertical_sync_lsb | (vertical_front_lsb << 4);
    // Upper 2 bits of these values.
    edid_block[11] = vertical_sync_msb
        | (vertical_front_msb << 2)
        | (horizontal_sync_msb << 4)
        | (horizontal_front_msb << 6);

    let width_millimeters_lsb: u8 = (info.width_millimeters & 0xFF) as u8; // least sig 8 bits
    let width_millimeters_msb: u8 = ((info.width_millimeters >> 8) & 0xF) as u8; // most sig 4 bits

    let height_millimeters_lsb: u8 = (info.height_millimeters & 0xFF) as u8; // least sig 8 bits
    let height_millimeters_msb: u8 = ((info.height_millimeters >> 8) & 0xF) as u8; // most sig 4 bits

    edid_block[12] = width_millimeters_lsb;
    edid_block[13] = height_millimeters_lsb;
    edid_block[14] = height_millimeters_msb | (width_millimeters_msb << 4);
}

// The EDID header. This is defined by the EDID spec.
fn populate_header(edid: &mut [u8]) {
    edid[0] = 0x00;
    edid[1] = 0xFF;
    edid[2] = 0xFF;
    edid[3] = 0xFF;
    edid[4] = 0xFF;
    edid[5] = 0xFF;
    edid[6] = 0xFF;
    edid[7] = 0x00;

    // Red Hat 'RHT' is also used in QEMU, though it is not technically officially assigned
    let manufacturer_name = b"RHT";
    // 00001 -> A, 00010 -> B, etc
    let manufacturer_id: u16 = manufacturer_name
        .iter()
        .map(|c| (c - b'A' + 1) & 0x1F)
        .fold(0u16, |res, lsb| (res << 5) | (lsb as u16));
    edid[8..10].copy_from_slice(&manufacturer_id.to_be_bytes());

    let manufacture_product_id: u16 = 1;
    edid[10..12].copy_from_slice(&manufacture_product_id.to_le_bytes());

    let serial_id: u32 = 1;
    edid[12..16].copy_from_slice(&serial_id.to_le_bytes());

    let manufacture_week: u8 = 30;
    edid[16] = manufacture_week;

    let manufacture_year: u32 = 2025;
    edid[17] = (manufacture_year - 1990u32) as u8;
}

// The standard timings are 8 timing modes with a lower priority (and different data format)
// than the 4 detailed timing modes.
fn populate_standard_timings(edid: &mut [u8], info: &EdidInfo) {
    const fn aspect_ratio(width: u32, height: u32) -> (u32, u32) {
        let divisor = gcd(width, height);
        (width / divisor, height / divisor)
    }

    const fn aspect_ratio_bits(width: u32, height: u32) -> u8 {
        match aspect_ratio(width, height) {
            (8, 5) => 0x0,
            (4, 3) => 0x1,
            (5, 4) => 0x2,
            (16, 9) => 0x3,
            _ => panic!("Not a standard aspect ratio"),
        }
    }

    const fn resolution(width: u32, height: u32) -> (u32, u32, u8) {
        (width, height, aspect_ratio_bits(width, height))
    }

    const RESOLUTIONS: [(u32, u32, u8); 8] = [
        resolution(800, 600),
        resolution(1280, 1024),
        resolution(1400, 1050),
        resolution(1440, 900),
        resolution(1600, 900),
        resolution(1680, 1050),
        resolution(1856, 1392),
        resolution(1920, 1200),
    ];

    let mut slot = 0;
    for (width, height, aspect_ratio_bits) in RESOLUTIONS {
        if width > info.width || height > info.height {
            continue;
        }
        edid[0x26 + (slot * 2)] = (width / 8 - 31) as u8;
        edid[0x27 + (slot * 2)] = aspect_ratio_bits << 6;
        slot += 1;
    }
    for i in slot..8 {
        edid[0x26 + (i * 2)] = 0x01;
        edid[0x27 + (i * 2)] = 0x01;
    }
}

// Per the EDID spec, needs to be 1 and 4.
fn populate_edid_version(edid: &mut [u8]) {
    edid[18] = 1;
    edid[19] = 4;
}

fn populate_size(edid: &mut [u8], info: &EdidInfo) {
    edid[21] = info.width_centimeters();
    edid[22] = info.height_centimeters();
}

fn calculate_checksum(edid: &mut [u8]) {
    let mut checksum: u8 = 0;
    for byte in edid.iter().take(EDID_DATA_LENGTH - 1) {
        checksum = checksum.wrapping_add(*byte);
    }

    if checksum != 0 {
        checksum = 255 - checksum + 1;
    }

    edid[127] = checksum;
}

const fn gcd(x: u32, y: u32) -> u32 {
    match y {
        0 => x,
        _ => gcd(y, x % y),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checksums(edid: &[u8]) {
        assert_eq!(edid.len(), (usize::from(edid[126]) + 1) * 128);
        for block in edid.chunks_exact(128) {
            assert_eq!(block.iter().fold(0u8, |sum, &b| sum.wrapping_add(b)), 0);
        }
        if edid.len() > 128 {
            let ext = &edid[128..];
            assert_eq!(&ext[..8], &[0x70, 0x13, 38, 3, 0, 1, 0, 12]);
            // Internal DisplayID checksum excludes the extension tag and padding.
            assert_eq!(ext[1..44].iter().fold(0u8, |s, &b| s.wrapping_add(b)), 0);
            assert!(ext[44..127].iter().all(|&b| b == 0));
        }
    }

    #[test]
    fn high_refresh_displayid_timings() {
        for (width, height, hz, expected_clock) in [
            (3840, 2160, 240, 212_160),
            (3840, 2160, 120, 106_080),
            (2560, 1440, 240, 97_270),
            (4095, 4095, 60, 105_820),
        ] {
            let params = EdidParams {
                refresh_rate: hz,
                ..Default::default()
            };
            let edid = EdidInfo::new(width, height, &params).bytes();
            assert_eq!(edid.len(), 256);
            checksums(&edid);
            let t = &edid[151..171];
            // Decode as Linux DRM does, including the pixel clock's +1.
            let clock = (u32::from(t[0]) | (u32::from(t[1]) << 8) | (u32::from(t[2]) << 16)) + 1;
            assert_eq!(clock, expected_clock);
            assert_eq!(t[3], 0x88); // Preferred, progressive, unspecified aspect ratio.
            let dimension = |i| u32::from(u16::from_le_bytes([t[i], t[i + 1]])) + 1;
            assert_eq!((dimension(4), dimension(12)), (width, height));
            assert_eq!((dimension(6), dimension(14)), (160, 50));
            assert_eq!((dimension(8), dimension(10)), (48, 32));
            assert_eq!((dimension(16), dimension(18)), (1, 3));
            let refresh = f64::from(clock) * 10_000.0
                / f64::from((width + dimension(6)) * (height + dimension(14)));
            assert!((refresh - f64::from(hz)).abs() < 0.01, "{refresh} Hz");
            // Preserve the base DTD as a clamped fallback for legacy readers.
            assert_eq!(u16::from_le_bytes([edid[54], edid[55]]), 65530);
        }
    }

    #[test]
    fn legacy_modes_remain_valid() {
        for (width, height, refresh_rate) in [
            (1920, 1080, 60),
            (1920, 1080, 240),
            (2560, 1440, 144),
            (3840, 2160, 60),
        ] {
            let params = EdidParams {
                refresh_rate,
                ..Default::default()
            };
            let edid = EdidInfo::new(width, height, &params).bytes();
            assert_eq!(edid.len(), 128, "{width}x{height}@{refresh_rate}");
            checksums(&edid);
        }
    }

    #[test]
    fn extension_starts_above_legacy_clock_limit() {
        let mut info = EdidInfo::new(3840, 2160, &EdidParams::default());
        // Isolate the rounded clock boundary from the blanking selection, with
        // both sides inside the base DTD's 12-bit fields.
        info.width = 4093;
        info.height = 1601;
        info.horizontal_blanking = 0;
        info.vertical_blanking = 0;
        info.refresh_rate = 100;
        assert_eq!(info.wanted_pixel_clock(), MAX_PIXEL_CLOCK);
        let legacy = info.bytes();
        assert_eq!(legacy.len(), 128);
        checksums(&legacy);
        info.width += 1;
        assert_eq!(info.wanted_pixel_clock(), MAX_PIXEL_CLOCK + 10);
        let extended = info.bytes();
        assert_eq!(extended.len(), 256);
        checksums(&extended);
    }

    #[test]
    fn wide_modes_use_displayid_with_a_legacy_fallback() {
        let hi = |lsb: u8, msb: u8| u32::from(lsb) | (u32::from(msb) << 8);
        for (width, height, fallback) in [
            (5120, 1440, (4095, 1151)),
            (4096, 2160, (4095, 2159)),
            (1440, 5120, (1151, 4095)),
            (7680, 2160, (4095, 1151)),
        ] {
            let edid = EdidInfo::new(width, height, &EdidParams::default()).bytes();
            assert_eq!(edid.len(), 256, "{width}x{height}");
            checksums(&edid);
            let t = &edid[151..171];
            let clock = (u32::from(t[0]) | (u32::from(t[1]) << 8) | (u32::from(t[2]) << 16)) + 1;
            let dimension = |i| u32::from(u16::from_le_bytes([t[i], t[i + 1]])) + 1;
            assert_eq!((dimension(4), dimension(12)), (width, height));
            assert_eq!(t[3], 0x88);
            let refresh = f64::from(clock) * 10_000.0
                / f64::from((width + dimension(6)) * (height + dimension(14)));
            assert!(
                (refresh - 60.0).abs() < 0.5,
                "{width}x{height}: {refresh} Hz"
            );
            // The base DTD keeps the aspect ratio and the refresh at a size it can hold.
            let dtd = &edid[54..72];
            let (w, h) = (hi(dtd[2], dtd[4] >> 4), hi(dtd[5], dtd[7] >> 4));
            assert_eq!((w, h), fallback, "{width}x{height}");
            let clock = f64::from(u16::from_le_bytes([dtd[0], dtd[1]])) * 10_000.0;
            let refresh =
                clock / f64::from((w + hi(dtd[3], dtd[4] & 0xf)) * (h + hi(dtd[6], dtd[7] & 0xf)));
            assert!(
                (refresh - 60.0).abs() < 0.5,
                "{width}x{height} fallback: {refresh} Hz"
            );
        }
    }

    #[test]
    fn displayid_clock_saturates_without_wrapping() {
        let params = EdidParams {
            refresh_rate: u32::MAX,
            ..Default::default()
        };
        let edid = EdidInfo::new(3840, 2160, &params).bytes();
        checksums(&edid);
        assert_eq!(&edid[151..154], &[0xff, 0xff, 0xff]);
    }

    #[test]
    fn displayid_parameters_describe_the_virtual_display() {
        let params = EdidParams {
            refresh_rate: 240,
            physical_size: PhysicalSize::DimensionsMillimeters(600, 340),
        };
        let edid = EdidInfo::new(3840, 2160, &params).bytes();
        checksums(&edid);
        assert_eq!(
            &edid[133..148],
            &[
                1, 0, 12, 0x70, 0x17, 0x48, 0x0d, // 600.0 x 340.0 mm
                0x00, 0x0f, 0x70, 0x08, // Direct native counts: 3840 x 2160
                0, 0xff, 76, 0x77, // No features; unspecified gamma; 1.76 aspect; 8 bpc
            ]
        );
        assert_eq!(&edid[148..151], &[3, 0, 20]);
    }

    #[test]
    fn displayid_physical_size_preserves_existing_dpi_units() {
        let params = EdidParams {
            refresh_rate: 240,
            ..Default::default()
        };
        let info = EdidInfo::new(3840, 2160, &params);
        // Existing 300-DPI conversion truncates to whole millimetres. Do not
        // reinterpret those values as centimetres or change legacy conversion.
        assert_eq!(
            (info.width_millimeters, info.height_millimeters),
            (325, 182)
        );
        let edid = info.bytes();
        assert_eq!(u16::from_le_bytes([edid[136], edid[137]]), 3250);
        assert_eq!(u16::from_le_bytes([edid[138], edid[139]]), 1820);
        checksums(&edid);
    }

    #[test]
    fn displayid_physical_sizes_do_not_wrap_or_invent_dimensions() {
        for (wmm, hmm, expected) in [
            (6553, 6553, (65530u16, 65530u16)),
            (6554, 340, (0, 0)),
            (600, 6554, (0, 0)),
            (u16::MAX, u16::MAX, (0, 0)),
            (0, 340, (0, 0)),
            (600, 0, (0, 0)),
            (0, 0, (0, 0)),
        ] {
            let params = EdidParams {
                refresh_rate: 240,
                physical_size: PhysicalSize::DimensionsMillimeters(wmm, hmm),
            };
            let edid = EdidInfo::new(3840, 2160, &params).bytes();
            assert_eq!(&edid[136..138], &expected.0.to_le_bytes());
            assert_eq!(&edid[138..140], &expected.1.to_le_bytes());
            assert_eq!(edid[146], if expected.0 == 0 { 78 } else { 0 });
            checksums(&edid);
        }
        // Invalid/extreme configured DPI remains unchanged in the legacy path,
        // but saturated/zero millimetres must not become misleading DisplayID sizes.
        for dpi in [0, 1, u32::MAX] {
            let params = EdidParams {
                refresh_rate: 240,
                physical_size: PhysicalSize::Dpi(dpi),
            };
            let edid = EdidInfo::new(3840, 2160, &params).bytes();
            assert_eq!(&edid[136..140], &[0, 0, 0, 0]);
            assert_eq!(edid[146], 78); // Fall back to native 16:9 ratio.
            checksums(&edid);
        }
    }

    #[test]
    fn displayid_native_pixel_counts_use_checked_direct_values() {
        let mut info = EdidInfo::new(3840, 2160, &EdidParams::default());
        for (width, height, expected) in [
            (1, 1, (1u16, 1u16)),
            (65535, 65535, (65535, 65535)),
            (65536, 2160, (0, 0)),
            (3840, 65536, (0, 0)),
            (u32::MAX, u32::MAX, (0, 0)),
            (0, 2160, (0, 0)),
            (3840, 0, (0, 0)),
        ] {
            info.width = width;
            info.height = height;
            let mut block = [0; 15];
            populate_displayid_parameters(&mut block, &info);
            assert_eq!(&block[7..9], &expected.0.to_le_bytes());
            assert_eq!(&block[9..11], &expected.1.to_le_bytes());
        }
    }

    #[test]
    fn displayid_aspect_ratios_have_explicit_rounding_and_saturation() {
        for (w, h, expected) in [
            (1, 1, 0),
            (16, 9, 78),
            (9, 16, 78),
            (600, 340, 76),
            (340, 600, 76),
            (355, 100, 255),
            (356, 100, 255),
            (100, 356, 255),
            (u32::MAX, 1, 255),
            (1, u32::MAX, 255),
            (u32::MAX, u32::MAX, 0),
            (0, 1, 0),
            (1, 0, 0),
            (0, 0, 0),
        ] {
            assert_eq!(displayid_aspect_ratio(w, h), expected, "{w}:{h}");
        }
        // Exercise the encoder, not just its ratio helper, at the upper boundary.
        for (wmm, hmm, expected) in [(355, 100, 255), (356, 100, 255), (100, 356, 255)] {
            let params = EdidParams {
                refresh_rate: 240,
                physical_size: PhysicalSize::DimensionsMillimeters(wmm, hmm),
            };
            let edid = EdidInfo::new(3840, 2160, &params).bytes();
            assert_eq!(edid[146], expected);
            checksums(&edid);
        }
    }
}
