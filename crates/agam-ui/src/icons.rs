//! Clean-room tray and app icon loading from embedded PNG/SVG bytes.
//!
//! UI icon family standard (v1.4 "Warm Quiet Studio"):
//! - Stroke width: 1.5px (`UI_ICON_STROKE_WIDTH`)
//! - Nav rail size: 16px (`UI_ICON_NAV_PX`)
//! - Inline action size: 14px (`UI_ICON_INLINE_PX`)

use agam_core::{AgamError, Result};
use tray_icon::Icon;

/// Consistent stroke width for all inline/nav SVG icons in `crates/agam-ui/ui/icons/`.
pub const UI_ICON_STROKE_WIDTH: f32 = 1.5;

/// Logical pixel size for navigation rail icons.
pub const UI_ICON_NAV_PX: u32 = 16;

/// Logical pixel size for inline control/action icons.
pub const UI_ICON_INLINE_PX: u32 = 14;

/// Embedded SVG emblem for documentation and desktop icon export.
pub const AGAM_SVG: &[u8] = include_bytes!("../../../assets/icons/agam.svg");

/// Embedded 32x32 RGBA PNG for the idle tray icon.
pub const TRAY_IDLE_PNG: &[u8] = include_bytes!("../../../assets/icons/agam-tray-idle.png");

/// Embedded 32x32 RGBA PNG for the listening/recording tray icon.
pub const TRAY_LISTENING_PNG: &[u8] =
    include_bytes!("../../../assets/icons/agam-tray-listening.png");

/// Embedded 32x32 RGBA PNG for the processing/refining tray icon.
pub const TRAY_PROCESSING_PNG: &[u8] =
    include_bytes!("../../../assets/icons/agam-tray-processing.png");

/// Embedded 32x32 RGBA PNG for the paused tray icon.
pub const TRAY_PAUSED_PNG: &[u8] = include_bytes!("../../../assets/icons/agam-tray-paused.png");

/// Visual tray icon state mapped from the dictation orchestrator state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TrayVisualState {
    #[default]
    Idle,
    Listening,
    Processing,
    Paused,
}

impl TrayVisualState {
    pub fn png_bytes(self) -> &'static [u8] {
        match self {
            Self::Idle => TRAY_IDLE_PNG,
            Self::Listening => TRAY_LISTENING_PNG,
            Self::Processing => TRAY_PROCESSING_PNG,
            Self::Paused => TRAY_PAUSED_PNG,
        }
    }
}

/// Decoded raw RGBA pixel buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Decode an embedded 8-bit RGBA PNG encoded with filter type 0 and stored DEFLATE blocks.
///
/// This keeps icon decoding strictly zero-dependency while preserving spec-compliant PNG files
/// in `assets/icons/`.
pub fn decode_rgba_png(bytes: &[u8]) -> Result<RgbaImage> {
    const SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if bytes.len() < 8 || &bytes[..8] != SIG {
        return Err(AgamError::Other("invalid PNG signature".into()));
    }

    let mut pos = 8usize;
    let mut width = 0u32;
    let mut height = 0u32;
    let mut idat = Vec::new();

    while pos + 12 <= bytes.len() {
        let len = u32::from_be_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]])
            as usize;
        let kind = &bytes[pos + 4..pos + 8];
        let data_start = pos + 8;
        let data_end = data_start
            .checked_add(len)
            .ok_or_else(|| AgamError::Other("PNG chunk length overflow".into()))?;
        if data_end + 4 > bytes.len() {
            return Err(AgamError::Other("truncated PNG chunk".into()));
        }
        let data = &bytes[data_start..data_end];
        pos = data_end + 4; // skip CRC

        match kind {
            b"IHDR" => {
                if data.len() != 13 {
                    return Err(AgamError::Other("invalid IHDR length".into()));
                }
                width = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
                height = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
                let bit_depth = data[8];
                let color_type = data[9];
                let interlace = data[12];
                if bit_depth != 8 || color_type != 6 || interlace != 0 {
                    return Err(AgamError::Other(format!(
                        "unsupported PNG format: depth={bit_depth}, color={color_type}, interlace={interlace}"
                    )));
                }
            }
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => break,
            _ => {}
        }
    }

    if width == 0 || height == 0 || idat.is_empty() {
        return Err(AgamError::Other("missing IHDR or IDAT in PNG".into()));
    }

    let raw = inflate_stored_zlib(&idat)?;
    let stride = (width as usize) * 4;
    let expected = (height as usize) * (stride + 1);
    if raw.len() != expected {
        return Err(AgamError::Other(format!(
            "unexpected decoded PNG size: got {}, expected {}",
            raw.len(),
            expected
        )));
    }

    let mut rgba = Vec::with_capacity((height as usize) * stride);
    for y in 0..height as usize {
        let row_start = y * (stride + 1);
        let filter = raw[row_start];
        if filter != 0 {
            return Err(AgamError::Other(format!(
                "unsupported PNG filter type {filter} on row {y}"
            )));
        }
        rgba.extend_from_slice(&raw[row_start + 1..row_start + 1 + stride]);
    }

    Ok(RgbaImage {
        width,
        height,
        rgba,
    })
}

/// Inflate a zlib stream composed of stored (uncompressed) DEFLATE blocks.
fn inflate_stored_zlib(zlib: &[u8]) -> Result<Vec<u8>> {
    if zlib.len() < 6 {
        return Err(AgamError::Other("zlib stream too short".into()));
    }
    let cmf = zlib[0];
    let flg = zlib[1];
    if (cmf & 0x0F) != 8 || ((u16::from(cmf) * 256 + u16::from(flg)) % 31) != 0 {
        return Err(AgamError::Other("invalid zlib header".into()));
    }
    let mut pos = 2usize;
    // Skip optional preset dictionary identifier (FDICT bit)
    if (flg & 0x20) != 0 {
        pos += 4;
    }

    let mut out = Vec::new();
    let end = zlib.len() - 4; // trailing Adler-32
    while pos < end {
        let header = zlib[pos];
        pos += 1;
        let bfinal = (header & 0x01) != 0;
        let btype = (header >> 1) & 0x03;
        if btype != 0 {
            return Err(AgamError::Other(format!(
                "unsupported DEFLATE block type {btype}; expected stored block (0)"
            )));
        }
        if pos + 4 > end {
            return Err(AgamError::Other("truncated stored DEFLATE block".into()));
        }
        let len = u16::from_le_bytes([zlib[pos], zlib[pos + 1]]) as usize;
        let nlen = u16::from_le_bytes([zlib[pos + 2], zlib[pos + 3]]) as usize;
        pos += 4;
        if (len ^ nlen) != 0xFFFF {
            return Err(AgamError::Other("DEFLATE LEN/NLEN mismatch".into()));
        }
        if pos + len > end {
            return Err(AgamError::Other("truncated stored DEFLATE payload".into()));
        }
        out.extend_from_slice(&zlib[pos..pos + len]);
        pos += len;
        if bfinal {
            break;
        }
    }
    Ok(out)
}

/// Load a `tray_icon::Icon` for the requested visual state.
pub fn load_tray_icon(state: TrayVisualState) -> Result<Icon> {
    let img = decode_rgba_png(state.png_bytes())?;
    Icon::from_rgba(img.rgba, img.width, img.height)
        .map_err(|e| AgamError::Other(format!("failed to create tray icon: {e}")))
}

/// Validate all embedded icon assets (used by tests and `--headless-smoke`).
pub fn validate_embedded_icons() -> Result<usize> {
    if AGAM_SVG.is_empty() || !AGAM_SVG.windows(4).any(|w| w == b"<svg") {
        return Err(AgamError::Other("embedded agam.svg is invalid".into()));
    }
    for state in [
        TrayVisualState::Idle,
        TrayVisualState::Listening,
        TrayVisualState::Processing,
        TrayVisualState::Paused,
    ] {
        let img = decode_rgba_png(state.png_bytes())?;
        if img.width != 32 || img.height != 32 || img.rgba.len() != 32 * 32 * 4 {
            return Err(AgamError::Other(format!(
                "icon {state:?} has unexpected dimensions {}x{}",
                img.width, img.height
            )));
        }
    }
    Ok(5) // svg + 4 tray pngs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_icons_decode_and_differ() {
        assert_eq!(validate_embedded_icons().unwrap(), 5);
        let idle = decode_rgba_png(TRAY_IDLE_PNG).unwrap();
        let listening = decode_rgba_png(TRAY_LISTENING_PNG).unwrap();
        let processing = decode_rgba_png(TRAY_PROCESSING_PNG).unwrap();
        let paused = decode_rgba_png(TRAY_PAUSED_PNG).unwrap();

        assert_ne!(idle.rgba, listening.rgba);
        assert_ne!(idle.rgba, processing.rgba);
        assert_ne!(idle.rgba, paused.rgba);
        assert_ne!(listening.rgba, processing.rgba);
        assert!(idle.rgba.as_chunks::<4>().0.iter().any(|px| px[3] > 200));
        assert!(paused.rgba.as_chunks::<4>().0.iter().any(|px| px[3] > 200));
    }
}
