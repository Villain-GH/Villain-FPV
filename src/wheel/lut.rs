//! Custom Force Feedback Lookup Table (`.lut`) loader and linear interpolator.
//!
//! Compatible with Assetto Corsa / WheelCheck / ikt Manual Transmission `.lut` files
//! (`in|out` pairs in `0.0..=1.0`, one per line or whitespace-separated). Useful for
//! linearizing gear- and belt-driven wheels (e.g., Logitech G29/G920, Thrustmaster T150/T300).

use std::path::Path;

const MAX_LUT_POINTS: usize = 512;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FfbLut {
    points: Vec<(f32, f32)>,
}

impl FfbLut {
    /// Parses an ikt / Assetto Corsa `.lut` file text (`in|out` pairs in `0..=1`).
    /// Rejects tables whose first output isn't near `0` or whose last isn't near `1`.
    pub fn parse(text: &str) -> Result<Self, &'static str> {
        let mut raw: Vec<(f32, f32)> = Vec::new();
        for token in text.split_whitespace() {
            let Some((a, b)) = token.split_once('|') else {
                continue;
            };
            let (Ok(inp), Ok(out)) = (a.parse::<f32>(), b.parse::<f32>()) else {
                continue;
            };
            if !inp.is_finite() || !out.is_finite() {
                continue;
            }
            raw.push((inp.clamp(0.0, 1.0), out.clamp(0.0, 1.0)));
        }
        if raw.len() < 2 {
            return Err("LUT has fewer than 2 valid in|out pairs");
        }
        raw.sort_by(|a, b| a.0.total_cmp(&b.0));
        // Deduplicate identical inputs (keep latest value).
        let mut dedup: Vec<(f32, f32)> = Vec::with_capacity(raw.len());
        for (x, y) in raw {
            if let Some(last) = dedup.last_mut()
                && (last.0 - x).abs() < 1e-6
            {
                last.1 = y;
            } else {
                dedup.push((x, y));
            }
        }
        if dedup.len() < 2 {
            return Err("LUT needs at least 2 distinct input points");
        }
        if dedup[0].1.abs() > 0.02 {
            return Err("LUT first output must be near 0.0");
        }
        if (dedup[dedup.len() - 1].1 - 1.0).abs() > 0.02 {
            return Err("LUT last output must be near 1.0");
        }
        let points = if dedup.len() > MAX_LUT_POINTS {
            let mut thinned = Vec::with_capacity(MAX_LUT_POINTS);
            let n = dedup.len() - 1;
            for i in 0..MAX_LUT_POINTS {
                let idx = (i * n + (MAX_LUT_POINTS - 1) / 2) / (MAX_LUT_POINTS - 1);
                thinned.push(dedup[idx]);
            }
            thinned
        } else {
            dedup
        };
        Ok(Self { points })
    }

    pub fn load_file(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read LUT {}: {e}", path.display()))?;
        Self::parse(&text).map_err(|e| format!("invalid LUT {}: {e}", path.display()))
    }

    pub fn is_active(&self) -> bool {
        self.points.len() >= 2
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    /// Maps a signed normalized force (`-1.0..=1.0`) through the LUT, preserving sign.
    pub fn apply_signed(&self, x: f32) -> f32 {
        if !self.is_active() || !x.is_finite() {
            return x.clamp(-1.0, 1.0);
        }
        let sign = x.signum();
        let mag = x.abs().clamp(0.0, 1.0);
        let mapped = self.lookup(mag);
        (sign * mapped).clamp(-1.0, 1.0)
    }

    fn lookup(&self, x: f32) -> f32 {
        let pts = &self.points;
        if x <= pts[0].0 {
            return pts[0].1;
        }
        let last = pts[pts.len() - 1];
        if x >= last.0 {
            return last.1;
        }
        let idx = pts.partition_point(|p| p.0 < x);
        let (x0, y0) = pts[idx.saturating_sub(1)];
        let (x1, y1) = pts[idx.min(pts.len() - 1)];
        let dx = x1 - x0;
        if dx <= 1e-7 {
            return y1;
        }
        let t = ((x - x0) / dx).clamp(0.0, 1.0);
        y0 + (y1 - y0) * t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_interpolates_signed_lut() {
        let lut = FfbLut::parse("0|0\n0.25|0.5\n0.5|0.75\n1.0|1.0\n").unwrap();
        assert!(lut.is_active());
        assert_eq!(lut.len(), 4);
        assert!((lut.apply_signed(0.0) - 0.0).abs() < 1e-6);
        assert!((lut.apply_signed(0.125) - 0.25).abs() < 1e-5);
        assert!((lut.apply_signed(-0.25) - (-0.5)).abs() < 1e-5);
        assert!((lut.apply_signed(1.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn rejects_invalid_endpoints() {
        assert!(FfbLut::parse("0|0.2\n1|1\n").is_err());
        assert!(FfbLut::parse("0|0\n1|0.8\n").is_err());
        assert!(FfbLut::parse("garbage").is_err());
    }
}
