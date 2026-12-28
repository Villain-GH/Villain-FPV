//! Per-wheel contact surface classification for GTA VI build `1.0.2.1`.
//!
//! Reads the wheel's live contact material index directly from `wheel + 0xa8` (when grounded,
//! `wheel + 0xa0 != 0`) and resolves the material's name from the game's global material manager
//! at `[base + 0xa9b33c0]` (`+0x10` index mask, `+0x18` count, `+0x1c` stride, `+0x20` entries,
//! `entry + 0x18` C-string name). Results are cached per material index in a lock-free table so
//! per-frame reads cost a single atomic load with zero LOS-probe flicker on both Linux and Windows.
//!
//! Surface taxonomy adapted from `Relys/GTAMOZA-VI` (MIT).

use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

/// Global material manager pointer RVA in GTA VI build `1.0.2.1`.
const MATERIAL_MGR_RVA: usize = 0x0a9b_33c0;
const MGR_MASK_OFF: u64 = 0x10;
const MGR_COUNT_OFF: u64 = 0x18;
const MGR_STRIDE_OFF: u64 = 0x1c;
const MGR_ENTRIES_OFF: u64 = 0x20;
const ENTRY_NAME_OFF: u64 = 0x18;

const WHEEL_CONTACT_MAT_OFF: u64 = 0xa0;
const WHEEL_MAT_INDEX_OFF: u64 = 0xa8;

const CACHE_LEN: usize = 2048;

static CACHE: [AtomicU8; CACHE_LEN] = [const { AtomicU8::new(0) }; CACHE_LEN];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum SurfaceKind {
    #[default]
    Asphalt = 1,
    Kerb = 2,
    Gravel = 3,
    Dirt = 4,
    Grass = 5,
    Sand = 6,
    SnowIce = 7,
}

impl SurfaceKind {
    pub fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            1 => Self::Asphalt,
            2 => Self::Kerb,
            3 => Self::Gravel,
            4 => Self::Dirt,
            5 => Self::Grass,
            6 => Self::Sand,
            7 => Self::SnowIce,
            _ => return None,
        })
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Asphalt => "ASPHALT",
            Self::Kerb => "KERB",
            Self::Gravel => "GRAVEL",
            Self::Dirt => "DIRT",
            Self::Grass => "GRASS",
            Self::Sand => "SAND",
            Self::SnowIce => "SNOW/ICE",
        }
    }

    /// Priority when combining surfaces across wheels (kerb & loose surfaces win over asphalt).
    pub fn priority(self) -> u8 {
        match self {
            Self::Asphalt => 0,
            Self::Grass => 1,
            Self::Dirt => 2,
            Self::Gravel => 3,
            Self::Sand => 4,
            Self::SnowIce => 5,
            Self::Kerb => 6,
        }
    }

    /// Returns true for non-asphalt / rough surfaces.
    pub fn is_offroad(self) -> bool {
        !matches!(self, Self::Asphalt | Self::Kerb)
    }
}

/// Classifies a GTA VI material name into a driving surface category.
pub fn classify_material_name(raw: &str) -> SurfaceKind {
    let n = raw.trim().to_ascii_lowercase();
    if n.is_empty() {
        return SurfaceKind::Asphalt;
    }
    const NON_DRIVABLE_PREFIXES: &[&str] = &[
        "veh_",
        "weapon_",
        "carcass_",
        "liq_",
        "vfx_",
        "script_",
        "phys_",
        "int_",
        "glass_",
        "emissive_",
        "destructible_",
        "animal_",
        "display_",
    ];
    if NON_DRIVABLE_PREFIXES.iter().any(|p| n.starts_with(p)) {
        return SurfaceKind::Asphalt;
    }
    if n.contains("rumble_strip") || n.contains("kerb") || n.contains("curb") {
        return SurfaceKind::Kerb;
    }
    if n.contains("_ice") || n.contains("snow") || n.contains("slush") {
        return SurfaceKind::SnowIce;
    }

    let is_terrain_like = n.starts_with("terrain_")
        || n.starts_with("pom_")
        || n.starts_with("deform_")
        || n.starts_with("submerged_")
        || n.starts_with("track_")
        || n.starts_with("stunt_")
        || n.starts_with("veg_")
        || matches!(
            n.as_str(),
            "road_dirt_track"
                | "road_dirt_track_loose"
                | "road_gravel"
                | "road_gravel_loose"
                | "road_sand_track"
                | "road_sand_track_loose"
                | "path_dirt_track"
                | "path_gravel"
                | "path_sand_track"
                | "railroad_gravel"
                | "obj_manure"
                | "obj_coal"
                | "obj_ash"
                | "obj_waste_pile"
        );
    if !is_terrain_like {
        return SurfaceKind::Asphalt;
    }
    if n.contains("sandstone")
        || n.contains("concrete")
        || n.contains("tree_trunk")
        || n.contains("veg_cactus")
        || n.contains("veg_coral")
        || n.contains("rock_hard")
        || n.contains("rock_moss")
        || n.contains("limestone")
        || n.contains("coral")
    {
        return SurfaceKind::Asphalt;
    }
    if n.contains("gravel") || n.contains("scree") {
        return SurfaceKind::Gravel;
    }
    if n.contains("mixed_sand_dirt") || n.contains("mixed_dirt_grass") {
        return SurfaceKind::Dirt;
    }
    if n.contains("sand") {
        return SurfaceKind::Sand;
    }
    if n.contains("grass")
        || n.contains("moss")
        || n.contains("marsh")
        || n.starts_with("veg_")
        || n.contains("periphyton_hard")
    {
        return SurfaceKind::Grass;
    }
    SurfaceKind::Dirt
}

fn ptr_ok(p: u64) -> bool {
    p >= 0x1_0000 && (p >> 47) == 0
}

fn read_cstr_name(addr: u64) -> Option<String> {
    if !ptr_ok(addr) {
        return None;
    }
    let bytes = crate::read_mem::<[u8; 64]>(addr as usize)?;
    let len = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    if len == 0 {
        return None;
    }
    std::str::from_utf8(&bytes[..len]).ok().map(str::to_owned)
}

/// Reads the live contact surface directly from a wheel object (`wheel + 0xa8`), resolving and
/// caching its material index through GTA VI's global material table `[base + 0xa9b33c0]`.
/// Returns `None` if the wheel is airborne or the table is not yet readable.
pub fn read_wheel_surface(base: usize, wheel_ptr: u64) -> Option<SurfaceKind> {
    if base == 0 || !ptr_ok(wheel_ptr) {
        return None;
    }
    let contact = crate::read_mem::<u64>((wheel_ptr + WHEEL_CONTACT_MAT_OFF) as usize)?;
    if contact == 0 {
        return None;
    }
    let raw_idx = crate::read_mem::<u64>((wheel_ptr + WHEEL_MAT_INDEX_OFF) as usize)?;
    let mgr = crate::read_mem::<u64>(base.checked_add(MATERIAL_MGR_RVA)?)?;
    if !ptr_ok(mgr) {
        return None;
    }
    let mask = crate::read_mem::<u64>((mgr + MGR_MASK_OFF) as usize)?;
    let count = crate::read_mem::<u32>((mgr + MGR_COUNT_OFF) as usize)? as u64;
    let idx = raw_idx & mask;
    if idx >= count {
        return None;
    }
    if (idx as usize) < CACHE_LEN
        && let Some(cached) = SurfaceKind::from_u8(CACHE[idx as usize].load(Relaxed))
    {
        return Some(cached);
    }
    let stride = crate::read_mem::<u32>((mgr + MGR_STRIDE_OFF) as usize)? as u64;
    let entries = crate::read_mem::<u64>((mgr + MGR_ENTRIES_OFF) as usize)?;
    if !ptr_ok(entries) || !(0x20..=0x1000).contains(&stride) {
        return None;
    }
    let name_ptr = crate::read_mem::<u64>((entries + idx * stride + ENTRY_NAME_OFF) as usize)?;
    let name = read_cstr_name(name_ptr)?;
    let kind = classify_material_name(&name);
    if (idx as usize) < CACHE_LEN {
        CACHE[idx as usize].store(kind as u8, Relaxed);
    }
    Some(kind)
}

/// Combines per-wheel surface readings into the primary vehicle surface.
pub fn combine_surfaces(surfaces: &[SurfaceKind]) -> SurfaceKind {
    surfaces
        .iter()
        .copied()
        .max_by_key(|s| s.priority())
        .unwrap_or(SurfaceKind::Asphalt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_gtavi_1021_material_names() {
        assert_eq!(classify_material_name("road_tarmac"), SurfaceKind::Asphalt);
        assert_eq!(
            classify_material_name("terrain_concrete_mini_golf"),
            SurfaceKind::Asphalt
        );
        assert_eq!(
            classify_material_name("road_rumble_strip"),
            SurfaceKind::Kerb
        );
        assert_eq!(
            classify_material_name("terrain_gravel_medium"),
            SurfaceKind::Gravel
        );
        assert_eq!(
            classify_material_name("terrain_mud_soft"),
            SurfaceKind::Dirt
        );
        assert_eq!(
            classify_material_name("terrain_grass_dead"),
            SurfaceKind::Grass
        );
        assert_eq!(
            classify_material_name("terrain_sand_loose"),
            SurfaceKind::Sand
        );
        assert_eq!(
            classify_material_name("terrain_snow_compact"),
            SurfaceKind::SnowIce
        );
        assert_eq!(classify_material_name("terrain_ice"), SurfaceKind::SnowIce);
        assert_eq!(
            classify_material_name("veh_metal_painted"),
            SurfaceKind::Asphalt
        );
    }

    #[test]
    fn combine_prefers_kerb_and_rough_surfaces() {
        assert_eq!(
            combine_surfaces(&[SurfaceKind::Asphalt, SurfaceKind::Kerb]),
            SurfaceKind::Kerb
        );
        assert_eq!(
            combine_surfaces(&[
                SurfaceKind::Asphalt,
                SurfaceKind::Gravel,
                SurfaceKind::Grass
            ]),
            SurfaceKind::Gravel
        );
        assert_eq!(combine_surfaces(&[]), SurfaceKind::Asphalt);
    }
}
