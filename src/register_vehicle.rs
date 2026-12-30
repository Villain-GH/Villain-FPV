//! Vehicle Registration & Claim (build 1.0.2.1):
//!
//! - Live vehicle claim + anti-theft wipe:
//!   - Strips all 5 anti-theft tracker hashes + `tracker` slot (`VEHICLE::_REMOVE_MOD_ITEM_FROM_VEHICLE`)
//!   - Disarms alarm (`SET_VEHICLE_ALARM`, `_STOP_VEHICLE_ALARM`)
//!   - Clears "Clone Key" immobilizer & hotwire flags (`SET_VEHICLE_DOORS_LOCKED`, `_SET_VEHICLE_NEEDS_KEYS`,
//!     `_SET_VEHICLE_NEVER_UNLOCKS`, `SET_VEHICLE_NEEDS_TO_BE_HOTWIRED`)
//!   - Clears stolen flag, marks owned by player, tracks position, prevents ambient despawn
//!   - Attaches a teal `blip_style_personal_vehicle` map blip (`0xD5287ECC`)
//! - Scooter Bros & Garage registration (experimental, live List 2 inventory transaction):
//!   - Looks up Lucia's shared vehicle inventory (`inv 0`, `player_lucia` = `0xD058819F`) even when playing as Jason
//!   - Queries open garage slots (`property_storage` `0xBAD2E902` -> `slotid_garage` `0x48C26615` -> free `slotid_vehicle_<k>`)
//!   - If a free garage slot exists: stores the vehicle state (`_ADD_VEHICLE_TO_STORED_VEHICLES`), commits a
//!     `CInventoryVehicleItem` (`0xDD245B9C` data block, `VehicleBitSets = 0x20`, no red-tag bit `0x10`) via the game's
//!     transaction builder, and links the live entity (`INVENTORY::_SET_ITEM_FOR_ENTITY`)
//!   - If no garage slot is free: opens an interactive overlay dialog offering a space bypass into
//!     `vehicle_storage_pool` (`0xD74179C5`, Scooter Bros phone-list container) or keeping the vehicle claimed only.
//!
//! All 1.0.2.1 RVAs and prologues are verified against `game_scarlett_master.exe`.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use pengvin_mod::hud::{Overlay, Utf8};

use crate::manual_gearbox::pad;

// ---- Build 1.0.2.1 RVAs & verified prologues -------------------------------

const N_PLAYER_PED: usize = 0x0450_4480; // PLAYER::PLAYER_PED_ID
const N_VEHICLE_IN: usize = 0x04BF_5050; // PED::GET_VEHICLE_PED_IS_IN
const N_GET_INV_OF_CHAR: usize = 0x03E8_A510; // INVENTORY::_INVENTORY_GET_INVENTORY_OF_CHARACTER
const N_FIND_GUID_FROM_ITEMID: usize = 0x03E8_9E90; // INVENTORY::_INVENTORY_FIND_GUID_FROM_ITEMID
const N_SET_ITEM_FOR_ENTITY: usize = 0x03E9_0980; // INVENTORY::_SET_ITEM_FOR_ENTITY

const N_GET_VEH_ITEM: usize = 0x04A8_29C0; // VEHICLE::_GET_CURRENT_VEHICLE_ITEM
const N_ADD_STORED_VEH: usize = 0x04A7_E700; // VEHICLE::_ADD_VEHICLE_TO_STORED_VEHICLES
const N_ADD_STORED_STATES: usize = 0x04A7_E690; // VEHICLE::_ADD_VEHICLE_TO_STORED_STATES

const N_REMOVE_MOD: usize = 0x04A8_CF40; // VEHICLE::_REMOVE_MOD_ITEM_FROM_VEHICLE
const N_SET_DOORS_LOCKED: usize = 0x04A9_2FE0; // VEHICLE::SET_VEHICLE_DOORS_LOCKED
const N_SET_NEEDS_KEYS: usize = 0x04A9_3EA0; // VEHICLE::_SET_VEHICLE_NEEDS_KEYS
const N_SET_NEVER_UNLOCKS: usize = 0x04A9_3F00; // VEHICLE::_SET_VEHICLE_NEVER_UNLOCKS
const N_SET_HOTWIRE: usize = 0x02B7_9190; // VEHICLE::SET_VEHICLE_NEEDS_TO_BE_HOTWIRED
const N_SET_ALARM: usize = 0x04A9_1BA0; // VEHICLE::SET_VEHICLE_ALARM
const N_STOP_ALARM: usize = 0x04A9_59E0; // VEHICLE::_STOP_VEHICLE_ALARM
const N_SET_IS_STOLEN: usize = 0x04A9_3AF0; // VEHICLE::SET_VEHICLE_IS_STOLEN
const N_SET_OWNED_BY_PLAYER: usize = 0x04A9_35A0; // VEHICLE::SET_VEHICLE_HAS_BEEN_OWNED_BY_PLAYER
const N_TRACK_POS: usize = 0x04A9_6270; // VEHICLE::_TRACK_VEHICLE_POSITION
const N_SET_MISSION_ENTITY: usize = 0x03C1_2F00; // ENTITY::SET_ENTITY_AS_MISSION_ENTITY

const N_BLIP_ADD_FOR_ENTITY: usize = 0x044B_C040; // MAP::BLIP_ADD_FOR_ENTITY
const N_REMOVE_BLIP: usize = 0x044C_2080; // MAP::REMOVE_BLIP

// Inventory manager & transaction builder (build 1.0.2.1).
const INV_MGR_PTR_RVA: usize = 0x0A92_2BD8; // CInventoryManager*
const NO_TX_RVA: usize = 0x0AB3_CD80; // u32 "no transaction" sentinel
const NO_ITEM_ID_RVA: usize = 0x0ABB_6900; // 16-byte "new instance" GUID sentinel
const VTABLE_VEHICLE_DATA_RVA: usize = 0x0655_D0B0; // 0xDD245B9C vehicle item data vtable

const READY_RVA: usize = 0x0012_9270;
const FIND_INV_LOCKED_RVA: usize = 0x00B4_4D50;
const FIND_BY_KEY128_RVA: usize = 0x0541_6470;
const NEW_TX_RVA: usize = 0x02EC_2410;
const FIND_SLOTS_RVA: usize = 0x008F_8C70;
const MAKE_CHANGE_RVA: usize = 0x02EB_A520;
const ADD_CHANGE_RVA: usize = 0x015A_4F20;
const FREE_CHANGE_RVA: usize = 0x00BF_E920;
const COMMIT_TX_RVA: usize = 0x00DA_ABA0;
const FREE_MEM_RVA: usize = 0x04D9_C130;

const TX_CHANGES_OFF: usize = 0x16C;
const SLOT_STRIDE: usize = 0x38;
const PAY_REASON: u32 = 0xBC94_03C8;

// Verified byte prologues from game_scarlett_master.exe (1.0.2.1).
const READY_PRO: [u8; 8] = [0x48, 0x89, 0xD0, 0x48, 0x85, 0xD2, 0x74, 0x0A];
const FIND_INV_PRO: [u8; 8] = [0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48];
const FIND_KEY128_PRO: [u8; 8] = [0x48, 0x83, 0x3A, 0x00, 0x74, 0x18, 0x48, 0x83];
const NEW_TX_PRO: [u8; 12] = [
    0x48, 0x83, 0xEC, 0x28, 0x89, 0xD0, 0x48, 0x8D, 0x54, 0x24, 0x27, 0x44,
];
const FIND_SLOTS_PRO: [u8; 12] = [
    0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81,
];
const MAKE_CHANGE_PRO: [u8; 12] = [
    0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x55, 0x53, 0x48, 0x81, 0xEC, 0x48,
];
const ADD_CHANGE_PRO: [u8; 12] = [
    0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x81, 0xEC, 0x18, 0x02, 0x00, 0x00,
];
const FREE_CHANGE_PRO: [u8; 12] = [
    0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48,
];
const COMMIT_TX_PRO: [u8; 12] = [
    0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x20, 0x48, 0x89, 0xD6, 0x49, 0x8B,
];
const FREE_MEM_PRO: [u8; 8] = [0xE9, 0x1B, 0x00, 0x00, 0x00, 0xCC, 0xCC, 0xCC];

// ---- Hashes ----------------------------------------------------------------

/// `joaat("player_lucia")`: Lucia's inventory (`inv 0`) stores all vehicles & properties for both leads.
const PLAYER_LUCIA_HASH: u32 = 0xD058_819F;
/// `joaat("blip_style_personal_vehicle")`
const BLIP_STYLE_PERSONAL_VEHICLE: u32 = 0xD528_7ECC;

// Storage containers & slot hashes.
const HASH_PROPERTY_STORAGE: u32 = 0xBAD2_E902; // property_storage
const HASH_IMPOUND_STORAGE: u32 = 0xA211_D786; // property_storage_impound
const HASH_PERSONAL_STORAGE: u32 = 0x9D96_6C16; // vehicle_storage_personal
const HASH_EXCLUSIVE_STORAGE: u32 = 0xAB5B_BF65; // vehicle_storage_exclusive
const HASH_POOL_STORAGE: u32 = 0xD741_79C5; // vehicle_storage_pool (Scooter Bros phone-list)

const SLOT_GARAGE: u32 = 0x48C2_6615; // slotid_garage
const SLOT_GARAGE_ALT: u32 = 0x6B5E_D08C; // ambient garage slot checked alongside slotid_garage
const SLOT_PROPERTY: u32 = 0xE99F_1E83; // slotid_property
const SLOT_VEHICLE_0: u32 = 0x2255_FA35; // slotid_vehicle_0

/// `PARKED_BITS` (`0x20`): game-written parked owned vehicle bitset without red-tag bit `0x10`.
const PARKED_BITS: i32 = 0x20;

// Anti-theft tracker items & slot hash (from Kerosene / VISE).
const TRACKER_SLOT: u32 = 0x8C57_0222; // joaat("tracker")
const TRACKER_ITEMS: [u32; 5] = [
    0x8BC8_BE8D, // basic_tracker
    0x3A40_2C7E, // integrated_tracker
    0xBCD8_A25F, // advanced_tracker
    0x6CFD_DD3E, // military_tracker
    0x2147_F71C, // 5th tracker item
];

// ---- Structs matching game memory layout -----------------------------------

#[repr(C)]
struct NativeFrame {
    args: *mut u64,
    returns: *mut u64,
    count: i32,
    reserved: i32,
}

#[repr(C, align(32))]
struct NativeBuf([u64; 16]);

struct NativeCall {
    args: NativeBuf,
    returns: NativeBuf,
    count: i32,
}

impl NativeCall {
    fn new() -> Self {
        Self {
            args: NativeBuf([0; 16]),
            returns: NativeBuf([0; 16]),
            count: 0,
        }
    }

    fn push_u64(&mut self, v: u64) {
        if (self.count as usize) < 16 {
            self.args.0[self.count as usize] = v;
            self.count += 1;
        }
    }

    fn push_u32(&mut self, v: u32) {
        self.push_u64(v as u64);
    }

    fn push_i32(&mut self, v: i32) {
        self.push_u64(v as u32 as u64);
    }

    fn push_bool(&mut self, v: bool) {
        self.push_u64(u64::from(v));
    }

    fn push_entity(&mut self, e: [u64; 2]) {
        self.push_u64(e[0]);
        self.push_u64(e[1]);
    }

    fn run(&mut self, base: usize, rva: usize) -> bool {
        let addr = base + rva;
        if crate::read_mem::<u8>(addr).is_none() {
            return false;
        }
        let mut frame = NativeFrame {
            args: self.args.0.as_mut_ptr(),
            returns: self.returns.0.as_mut_ptr(),
            count: self.count,
            reserved: 0,
        };
        unsafe {
            let f: unsafe extern "win64" fn(*mut NativeFrame) = std::mem::transmute(addr);
            f(&mut frame);
        }
        true
    }
}

/// Game `SlotList` filled by `FIND_SLOTS_RVA` (`0x008F8C70`).
#[repr(C, align(16))]
struct SlotList {
    capacity: u32,
    count: u32,
    data: *mut u8,
    own: [u8; 4 * SLOT_STRIDE],
}

/// Game `0xDD245B9C` vehicle inventory item payload (`0x40` bytes, at `node + 0x48`).
#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct VehicleItemData {
    vtable: u64,          // +0x00: base + 0x0655D0B0
    mod_shop: i32,        // +0x08: ModShops (0)
    parking_spot: i32,    // +0x0C: ParkingSpots (slotid_vehicle_<k> or 0)
    owner: i32,           // +0x10: Owners (0 for parked garage car)
    serial_number: i32,   // +0x14: SerialNumbers (fresh non-zero)
    name_opt1: i32,       // +0x18: NameOptions1 (0)
    name_opt2: i32,       // +0x1C: NameOptions2 (0)
    save_key: i32,        // +0x20: SaveKeys (from _ADD_VEHICLE_TO_STORED_VEHICLES)
    vehicle_bit_set: i32, // +0x24: VehicleBitSets (0x20 = PARKED_BITS, no red-tag 0x10)
    property: i32,        // +0x28: Properties (property item hash or 0)
    repair_cost: i32,     // +0x2C: RepairCosts (0)
    original_preset: i32, // +0x30: OriginalPresets (0)
    last_radio: i32,      // +0x34: LastRadioStations (0)
    flag_953769aa: u8,    // +0x38: $0x953769aa (1 = true)
    _pad: [u8; 7],        // +0x39..+0x3F
}

const _: () = {
    assert!(size_of::<VehicleItemData>() == 0x40);
    assert!(std::mem::offset_of!(VehicleItemData, parking_spot) == 0x0C);
    assert!(std::mem::offset_of!(VehicleItemData, serial_number) == 0x14);
    assert!(std::mem::offset_of!(VehicleItemData, save_key) == 0x20);
    assert!(std::mem::offset_of!(VehicleItemData, vehicle_bit_set) == 0x24);
    assert!(std::mem::offset_of!(VehicleItemData, property) == 0x28);
    assert!(std::mem::offset_of!(VehicleItemData, flag_953769aa) == 0x38);
};

#[repr(C, align(16))]
#[derive(Clone, Copy)]
struct SlotTarget {
    slot_bytes: [u8; SLOT_STRIDE],
    slot_id: u32,
    property_hash: u32,
    is_garage: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlotKind {
    Garage { property_hash: u32 },
    Pool,
    Personal,
    Skip,
}

// ---- Pending actions, dialog & toast state ---------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PendingAction {
    None,
    RegisterAuto,
    RemoveTrackers,
    BypassToPool,
}

#[derive(Clone, Copy)]
struct PendingBypass {
    vehicle: [u64; 2],
    veh_item: u32,
    pool_target: Option<SlotTarget>,
}

struct Toast {
    title: String,
    detail: String,
    accent: [f32; 4],
    until: Instant,
}

struct Dialog {
    cursor: usize, // 0 = Bypass to Scooter Bros Pool, 1 = Keep Claimed Only
    has_pool_target: bool,
    mouse_lmb_was_down: bool,
    kb_up_was_down: bool,
    kb_down_was_down: bool,
    kb_enter_was_down: bool,
    kb_esc_was_down: bool,
    pad_up_was_down: bool,
    pad_down_was_down: bool,
    pad_a_was_down: bool,
    pad_b_was_down: bool,
}

impl Dialog {
    fn new(has_pool_target: bool) -> Self {
        Self {
            cursor: 0,
            has_pool_target,
            mouse_lmb_was_down: true,
            kb_up_was_down: true,
            kb_down_was_down: true,
            kb_enter_was_down: true,
            kb_esc_was_down: true,
            pad_up_was_down: true,
            pad_down_was_down: true,
            pad_a_was_down: true,
            pad_b_was_down: true,
        }
    }
}

struct RegisterState {
    pending: PendingAction,
    bypass_ctx: Option<PendingBypass>,
    dialog: Option<Dialog>,
    toast: Option<Toast>,
    blip: i32,
}

impl RegisterState {
    const fn new() -> Self {
        Self {
            pending: PendingAction::None,
            bypass_ctx: None,
            dialog: None,
            toast: None,
            blip: 0,
        }
    }
}

static STATE: Mutex<RegisterState> = Mutex::new(RegisterState::new());
static TITLE_BASE: AtomicUsize = AtomicUsize::new(0);
static PENDING_WORK: AtomicBool = AtomicBool::new(false);
static DIALOG_OPEN: AtomicBool = AtomicBool::new(false);
static TX_VERIFIED: OnceLock<bool> = OnceLock::new();

// ---- Public API ------------------------------------------------------------

pub fn set_title_base(base: usize) {
    TITLE_BASE.store(base, Ordering::Release);
}

/// Queues a Register Vehicle action (called from keyboard/gamepad hotkey handlers).
pub fn queue_register() {
    if let Ok(mut st) = STATE.lock() {
        if st.dialog.is_some() {
            return;
        }
        st.pending = PendingAction::RegisterAuto;
    }
    PENDING_WORK.store(true, Ordering::Release);
    crate::gps::wake_script_tick();
}

/// Queues stripping every anti-theft tracker from the current vehicle (menu button).
pub fn queue_remove_trackers() {
    if let Ok(mut st) = STATE.lock() {
        if st.dialog.is_some() {
            return;
        }
        st.pending = PendingAction::RemoveTrackers;
    }
    PENDING_WORK.store(true, Ordering::Release);
    crate::gps::wake_script_tick();
}

pub fn has_pending_work() -> bool {
    PENDING_WORK.load(Ordering::Acquire)
}

pub fn is_dialog_open() -> bool {
    DIALOG_OPEN.load(Ordering::Acquire)
}

/// True when either the No Garage Space dialog or a bottom status toast needs full-screen overlay space.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub fn has_overlay() -> bool {
    if is_dialog_open() {
        return true;
    }
    STATE
        .lock()
        .is_ok_and(|st| st.toast.as_ref().is_some_and(|t| Instant::now() < t.until))
}

fn show_toast(title: &str, detail: &str, accent: [f32; 4]) {
    if let Ok(mut st) = STATE.lock() {
        st.toast = Some(Toast {
            title: title.to_owned(),
            detail: detail.to_owned(),
            accent,
            until: Instant::now() + Duration::from_secs(4),
        });
    }
}

fn open_no_space_dialog(ctx: PendingBypass) {
    let has_pool = ctx.pool_target.is_some();
    if let Ok(mut st) = STATE.lock() {
        st.bypass_ctx = Some(ctx);
        st.dialog = Some(Dialog::new(has_pool));
    }
    DIALOG_OPEN.store(true, Ordering::Release);
    crate::platform_input::set_overlay_focus(true);
}

fn close_dialog() {
    if let Ok(mut st) = STATE.lock() {
        st.dialog = None;
    }
    DIALOG_OPEN.store(false, Ordering::Release);
    if !crate::overlay_menu::is_open() {
        crate::platform_input::set_overlay_focus(false);
    }
}

// ---- Pure helpers (unit-tested) --------------------------------------------

#[inline]
fn swap_words(v: u64) -> u64 {
    v.rotate_left(32)
}

fn internal_to_script_guid(internal: [u64; 2]) -> [u64; 2] {
    [swap_words(internal[0]), swap_words(internal[1])]
}

fn script_to_internal_guid(script: [u64; 2]) -> [u64; 2] {
    [swap_words(script[0]), swap_words(script[1])]
}

fn pick_fresh_serial(existing: &[i32], seed: u32) -> i32 {
    let mut cand = (seed ^ 0x5A3C_91E7).max(0x1000) & 0x7FFF_FFFF;
    for _ in 0..4096 {
        let s = cand as i32;
        if s > 0 && !existing.contains(&s) {
            return s;
        }
        cand = cand.wrapping_mul(1_664_525).wrapping_add(1_013_904_223) & 0x7FFF_FFFF;
        if cand < 0x1000 {
            cand |= 0x1000;
        }
    }
    0x4000_0001
}

fn classify_ancestors(owner_slot: u32, chain: &[(u32, u32)]) -> SlotKind {
    // chain: [(item_hash, slot_id), ...] starting from owner node upward to root.
    let mut property_hash = 0u32;
    let mut is_garage = owner_slot == SLOT_GARAGE || owner_slot == SLOT_GARAGE_ALT;
    let mut under_property_storage = false;
    let mut is_pool = false;
    let mut is_personal = false;

    for &(item_hash, slot_id) in chain {
        if item_hash == HASH_IMPOUND_STORAGE || item_hash == HASH_EXCLUSIVE_STORAGE {
            return SlotKind::Skip;
        }
        if slot_id == SLOT_PROPERTY && property_hash == 0 {
            property_hash = item_hash;
        }
        if item_hash == HASH_PROPERTY_STORAGE {
            under_property_storage = true;
        }
        if item_hash == HASH_POOL_STORAGE {
            is_pool = true;
        }
        if item_hash == HASH_PERSONAL_STORAGE {
            is_personal = true;
        }
        if slot_id == SLOT_GARAGE || slot_id == SLOT_GARAGE_ALT {
            is_garage = true;
        }
    }

    if is_garage || under_property_storage {
        SlotKind::Garage { property_hash }
    } else if is_pool {
        SlotKind::Pool
    } else if is_personal {
        SlotKind::Personal
    } else {
        SlotKind::Skip
    }
}

// ---- Signature verification & memory readers -------------------------------

fn check_bytes<const N: usize>(base: usize, rva: usize, expected: &[u8; N]) -> bool {
    crate::call_site_ok(base, rva, expected)
}

fn tx_supported(base: usize) -> bool {
    *TX_VERIFIED.get_or_init(|| {
        let ok = check_bytes(base, READY_RVA, &READY_PRO)
            && check_bytes(base, FIND_INV_LOCKED_RVA, &FIND_INV_PRO)
            && check_bytes(base, FIND_BY_KEY128_RVA, &FIND_KEY128_PRO)
            && check_bytes(base, NEW_TX_RVA, &NEW_TX_PRO)
            && check_bytes(base, FIND_SLOTS_RVA, &FIND_SLOTS_PRO)
            && check_bytes(base, MAKE_CHANGE_RVA, &MAKE_CHANGE_PRO)
            && check_bytes(base, ADD_CHANGE_RVA, &ADD_CHANGE_PRO)
            && check_bytes(base, FREE_CHANGE_RVA, &FREE_CHANGE_PRO)
            && check_bytes(base, COMMIT_TX_RVA, &COMMIT_TX_PRO)
            && check_bytes(base, FREE_MEM_RVA, &FREE_MEM_PRO)
            && crate::read_mem::<u64>(base + VTABLE_VEHICLE_DATA_RVA).is_some();
        crate::log(&format!(
            "register_vehicle: List 2 inventory transaction signatures verified={ok}"
        ));
        ok
    })
}

fn node_item_hash(node: usize) -> u32 {
    let Some(def) = crate::read_mem::<usize>(node + 0x38) else {
        return 0;
    };
    if def < 0x10000 {
        return 0;
    }
    crate::read_mem::<u32>(def + 0x08).unwrap_or(0)
}

fn classify_container_node(owner: usize) -> SlotKind {
    if owner < 0x10000 {
        return SlotKind::Skip;
    }
    let owner_slot = crate::read_mem::<u32>(owner + 0x40).unwrap_or(0);
    let mut chain = [(0u32, 0u32); 16];
    let mut len = 0usize;
    let mut cur = owner;
    while cur >= 0x10000 && len < chain.len() {
        let item_hash = node_item_hash(cur);
        let slot_id = crate::read_mem::<u32>(cur + 0x40).unwrap_or(0);
        chain[len] = (item_hash, slot_id);
        len += 1;
        let next = crate::read_mem::<usize>(cur + 0x30).unwrap_or(0);
        if next == cur {
            break;
        }
        cur = next;
    }
    classify_ancestors(owner_slot, &chain[..len])
}

struct LuciaInventory {
    inv_id: i32,
    inv: usize,
    storage: usize,
    query: usize,
}

fn get_lucia_inventory(base: usize) -> Option<LuciaInventory> {
    if !tx_supported(base) {
        return None;
    }
    let mut c = NativeCall::new();
    c.push_u32(PLAYER_LUCIA_HASH);
    if !c.run(base, N_GET_INV_OF_CHAR) {
        return None;
    }
    let inv_id = c.returns.0[0] as u32 as i32;
    if inv_id == -1 || inv_id == 0 {
        return None;
    }
    let mgr = crate::read_mem::<usize>(base + INV_MGR_PTR_RVA)?;
    if mgr < 0x10000 {
        return None;
    }
    let find_inv: unsafe extern "win64" fn(usize, u32) -> usize =
        unsafe { std::mem::transmute(base + FIND_INV_LOCKED_RVA) };
    let inv = unsafe { find_inv(mgr, inv_id as u32) };
    if inv < 0x10000 {
        return None;
    }
    let ready_id = crate::read_mem::<u32>(inv + 0x0C)?;
    let storage = crate::read_mem::<usize>(inv + 0x10)?;
    let query = crate::read_mem::<usize>(inv + 0x198)?;
    if storage < 0x10000 || query < 0x10000 {
        return None;
    }
    let ready_fn: unsafe extern "win64" fn(u32, usize) -> u32 =
        unsafe { std::mem::transmute(base + READY_RVA) };
    if unsafe { ready_fn(ready_id, storage) } == 0 {
        return None;
    }
    Some(LuciaInventory {
        inv_id,
        inv,
        storage,
        query,
    })
}

fn list_vehicle_nodes(inv: usize) -> Vec<usize> {
    let mut out = Vec::new();
    let Some(list_ptr) = crate::read_mem::<usize>(inv + 0x510) else {
        return out;
    };
    if list_ptr < 0x10000 {
        return out;
    }
    let count = crate::read_mem::<u32>(list_ptr + 0x14)
        .unwrap_or(0)
        .min(512) as usize;
    let items_ptr = crate::read_mem::<usize>(list_ptr + 0x18).unwrap_or(0);
    if items_ptr < 0x10000 || count == 0 {
        return out;
    }
    out.reserve(count);
    for i in 0..count {
        if let Some(p) = crate::read_mem::<usize>(items_ptr + i * 8)
            && p >= 0x10000
        {
            out.push(p);
        }
    }
    out
}

fn find_pool_container_fallback(base: usize, lucia: &LuciaInventory) -> Option<SlotTarget> {
    // Look up `vehicle_storage_pool` (0xD74179C5) container GUID directly in Lucia's inventory.
    let mut script_guid = [0u64; 2];
    let mut c = NativeCall::new();
    c.push_i32(lucia.inv_id);
    c.push_u32(HASH_POOL_STORAGE);
    c.push_u64(script_guid.as_mut_ptr() as usize as u64);
    if !c.run(base, N_FIND_GUID_FROM_ITEMID) || (c.returns.0[0] & 0xFF) == 0 {
        return None;
    }
    if script_guid == [0, 0] {
        return None;
    }
    let internal = script_to_internal_guid(script_guid);
    let find_key: unsafe extern "win64" fn(usize, *const [u64; 2]) -> usize =
        unsafe { std::mem::transmute(base + FIND_BY_KEY128_RVA) };
    let node = unsafe { find_key(lucia.storage, &internal) };
    if node < 0x10000 {
        return None;
    }
    let mut slot_bytes = [0u8; SLOT_STRIDE];
    slot_bytes[0..8].copy_from_slice(&internal[0].to_le_bytes());
    slot_bytes[8..16].copy_from_slice(&internal[1].to_le_bytes());
    slot_bytes[0x20..0x28].copy_from_slice(&1i64.to_le_bytes());
    slot_bytes[0x30..0x34].copy_from_slice(&SLOT_VEHICLE_0.to_le_bytes());
    Some(SlotTarget {
        slot_bytes,
        slot_id: SLOT_VEHICLE_0,
        property_hash: 0,
        is_garage: false,
    })
}

fn find_vehicle_slots(
    base: usize,
    lucia: &LuciaInventory,
    veh_item: u32,
) -> (Option<SlotTarget>, Option<SlotTarget>) {
    let mut slots = SlotList {
        capacity: 4,
        count: 0,
        data: std::ptr::null_mut(),
        own: [0; 4 * SLOT_STRIDE],
    };
    slots.data = slots.own.as_mut_ptr();

    let find_slots: unsafe extern "win64" fn(
        usize,
        u32,
        i64,
        *mut SlotList,
        *mut c_void,
        *mut c_void,
    ) -> u8 = unsafe { std::mem::transmute(base + FIND_SLOTS_RVA) };
    let find_key: unsafe extern "win64" fn(usize, *const [u64; 2]) -> usize =
        unsafe { std::mem::transmute(base + FIND_BY_KEY128_RVA) };
    let free_fn: unsafe extern "win64" fn(*mut c_void) =
        unsafe { std::mem::transmute(base + FREE_MEM_RVA) };

    let found = unsafe {
        find_slots(
            lucia.query,
            veh_item,
            1,
            &mut slots,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    } != 0;

    let mut garage_target: Option<SlotTarget> = None;
    let mut pool_target: Option<SlotTarget> = None;
    let mut personal_target: Option<SlotTarget> = None;
    // UNDO-NOTE (2026-12-29, commit 1d1a3f1, added unprompted while diagnosing "no free garage space"
    // on a Comet S2; owner kept it): this log line and the per-slot line below only write to the log.
    // Delete both to undo; behaviour is unchanged.
    crate::log(&format!(
        "register_vehicle: slot query item={veh_item:#x} found={found} count={}",
        slots.count
    ));

    if found && !slots.data.is_null() {
        let count = (slots.count as usize).min(256);
        for k in 0..count {
            let entry_addr = (slots.data as usize) + k * SLOT_STRIDE;
            let Some(entry) = crate::read_mem::<[u8; SLOT_STRIDE]>(entry_addr) else {
                continue;
            };
            let g0 = u64::from_le_bytes(entry[0..8].try_into().unwrap());
            let g1 = u64::from_le_bytes(entry[8..16].try_into().unwrap());
            let fits = i64::from_le_bytes(entry[0x20..0x28].try_into().unwrap());
            let slot_id = u32::from_le_bytes(entry[0x30..0x34].try_into().unwrap());
            if fits <= 0 || slot_id == 0 || (g0 == 0 && g1 == 0) {
                continue;
            }
            let owner_guid = [g0, g1];
            let owner = unsafe { find_key(lucia.storage, &owner_guid) };
            let kind = classify_container_node(owner);
            if k < 8 {
                crate::log(&format!(
                    "register_vehicle: slot {k}: id={slot_id:#x} fits={fits} owner_node={} kind={kind:?}",
                    if owner >= 0x10000 { "found" } else { "missing" }
                ));
            }
            match kind {
                SlotKind::Garage { property_hash } if garage_target.is_none() => {
                    garage_target = Some(SlotTarget {
                        slot_bytes: entry,
                        slot_id,
                        property_hash,
                        is_garage: true,
                    });
                }
                SlotKind::Pool if pool_target.is_none() => {
                    pool_target = Some(SlotTarget {
                        slot_bytes: entry,
                        slot_id,
                        property_hash: 0,
                        is_garage: false,
                    });
                }
                SlotKind::Personal if personal_target.is_none() => {
                    personal_target = Some(SlotTarget {
                        slot_bytes: entry,
                        slot_id,
                        property_hash: 0,
                        is_garage: false,
                    });
                }
                _ => {}
            }
        }
    }

    if !slots.data.is_null() && slots.data != slots.own.as_mut_ptr() {
        unsafe { free_fn(slots.data.cast::<c_void>()) };
    }

    let bypass = pool_target
        .or(personal_target)
        .or_else(|| find_pool_container_fallback(base, lucia));
    (garage_target, bypass)
}

fn commit_vehicle_to_slot(
    base: usize,
    lucia: &LuciaInventory,
    veh: [u64; 2],
    veh_item: u32,
    target: &SlotTarget,
) -> Result<i32, &'static str> {
    // Capture existing vehicle nodes & serials before commit.
    let before_nodes = list_vehicle_nodes(lucia.inv);
    let existing_serials: Vec<i32> = before_nodes
        .iter()
        .filter_map(|&n| crate::read_mem::<i32>(n + 0x5C))
        .collect();
    let seed = (veh[0] as u32) ^ ((veh[1] >> 16) as u32) ^ veh_item;
    let serial_number = pick_fresh_serial(&existing_serials, seed);

    // Store live vehicle state record so Scooter Bros spawns THIS car (paint, mods, plate).
    let mut store = NativeCall::new();
    store.push_entity(veh);
    let mut save_key = if store.run(base, N_ADD_STORED_VEH) {
        store.returns.0[0] as u32 as i32
    } else {
        0
    };
    if save_key == 0 {
        let mut fallback = NativeCall::new();
        fallback.push_entity(veh);
        fallback.push_bool(true);
        if fallback.run(base, N_ADD_STORED_STATES) {
            save_key = fallback.returns.0[0] as u32 as i32;
        }
    }

    let parking_spot = if target.is_garage {
        target.slot_id as i32
    } else {
        0
    };
    let property = if target.is_garage {
        target.property_hash as i32
    } else {
        0
    };

    let veh_data = VehicleItemData {
        vtable: (base + VTABLE_VEHICLE_DATA_RVA) as u64,
        mod_shop: 0,
        parking_spot,
        owner: 0,
        serial_number,
        name_opt1: 0,
        name_opt2: 0,
        save_key,
        vehicle_bit_set: PARKED_BITS,
        property,
        repair_cost: 0,
        original_preset: 0,
        last_radio: 0,
        flag_953769aa: 1,
        _pad: [0; 7],
    };

    let Some(no_tx) = crate::read_mem::<u32>(base + NO_TX_RVA) else {
        return Err("transaction sentinel unreadable");
    };
    let Some(no_item_id) = crate::read_mem::<[u8; 16]>(base + NO_ITEM_ID_RVA) else {
        return Err("item id sentinel unreadable");
    };

    let new_tx: unsafe extern "win64" fn(usize, u32, u8, u32) -> usize =
        unsafe { std::mem::transmute(base + NEW_TX_RVA) };
    let make_change: unsafe extern "win64" fn(
        *mut u8,
        u32,
        i64,
        *const u8,
        u32,
        u8,
        u32,
        *const u8,
        *const VehicleItemData,
        u8,
    ) = unsafe { std::mem::transmute(base + MAKE_CHANGE_RVA) };
    let add_change: unsafe extern "win64" fn(usize, *mut u8, u8) =
        unsafe { std::mem::transmute(base + ADD_CHANGE_RVA) };
    let free_change: unsafe extern "win64" fn(*mut u8) =
        unsafe { std::mem::transmute(base + FREE_CHANGE_RVA) };
    let commit_tx: unsafe extern "win64" fn(usize, *mut u32, *mut usize) =
        unsafe { std::mem::transmute(base + COMMIT_TX_RVA) };

    let mut tx = unsafe { new_tx(lucia.query, PAY_REASON, 0, 0) };
    if tx < 0x10000 {
        return Err("transaction creation failed");
    }

    #[repr(C, align(16))]
    struct ChangeBuf([u8; 0x200]);
    let mut change = ChangeBuf([0; 0x200]);
    let mut tx_id = no_tx;

    unsafe {
        make_change(
            change.0.as_mut_ptr(),
            veh_item,
            1,
            target.slot_bytes.as_ptr(),
            target.slot_id,
            0,
            PAY_REASON,
            no_item_id.as_ptr(),
            &veh_data,
            1,
        );
        add_change(tx, change.0.as_mut_ptr(), 0);
        free_change(change.0.as_mut_ptr());

        let pending_changes = crate::read_mem::<u32>(tx + TX_CHANGES_OFF).unwrap_or(0);
        if pending_changes > 0 {
            commit_tx(lucia.query, &mut tx_id, &mut tx);
        } else if let Some(vtbl) = crate::read_mem::<usize>(tx)
            && vtbl >= 0x10000
            && let Some(dtor) = crate::read_mem::<usize>(vtbl + 24)
            && dtor >= 0x10000
        {
            let del: unsafe extern "win64" fn(usize, u32) = std::mem::transmute(dtor);
            del(tx, 1);
        }
    }

    if tx_id == no_tx {
        return Err("inventory refused vehicle transaction");
    }

    // Locate the newly committed List 2 vehicle node to verify its metadata & link the live entity.
    let after_nodes = list_vehicle_nodes(lucia.inv);
    let new_node = after_nodes
        .iter()
        .copied()
        .find(|n| !before_nodes.contains(n))
        .or_else(|| {
            after_nodes
                .iter()
                .copied()
                .find(|&n| save_key != 0 && crate::read_mem::<i32>(n + 0x68) == Some(save_key))
        });

    if let Some(node) = new_node {
        // Ensure all List 2 metadata fields are populated cleanly (save-dirty hash auto-detects writes).
        let _ = crate::write_mem::<i32>(node + 0x54, parking_spot);
        let _ = crate::write_mem::<i32>(node + 0x5C, serial_number);
        let _ = crate::write_mem::<i32>(node + 0x68, save_key);
        let _ = crate::write_mem::<i32>(node + 0x6C, PARKED_BITS);
        let _ = crate::write_mem::<i32>(node + 0x70, property);
        let _ = crate::write_mem::<u8>(node + 0x80, 1);

        if let (Some(g0), Some(g1)) = (
            crate::read_mem::<u64>(node + 0x20),
            crate::read_mem::<u64>(node + 0x28),
        ) && (g0 != 0 || g1 != 0)
        {
            let mut script_guid = internal_to_script_guid([g0, g1]);
            let mut link = NativeCall::new();
            link.push_i32(lucia.inv_id);
            link.push_entity(veh);
            link.push_u64(script_guid.as_mut_ptr() as usize as u64);
            let _ = link.run(base, N_SET_ITEM_FOR_ENTITY);
        }
    }

    Ok(save_key)
}

// ---- Live Claim + Anti-Theft + Teal Map Blip -------------------------------

/// Strips all 5 anti-theft tracker items and the `tracker` slot from a vehicle.
fn strip_trackers(base: usize, veh: [u64; 2]) {
    for item in TRACKER_ITEMS {
        let mut c = NativeCall::new();
        c.push_entity(veh);
        c.push_u32(item);
        let _ = c.run(base, N_REMOVE_MOD);
    }
    let mut c = NativeCall::new();
    c.push_entity(veh);
    c.push_u32(TRACKER_SLOT);
    let _ = c.run(base, N_REMOVE_MOD);
}

fn claim_and_blip_vehicle(base: usize, veh: [u64; 2]) {
    // 1. Strip all 5 anti-theft trackers + the "tracker" slot.
    strip_trackers(base, veh);

    // 2. Disarm alarm & stop horn.
    {
        let mut c = NativeCall::new();
        c.push_entity(veh);
        c.push_bool(false);
        let _ = c.run(base, N_SET_ALARM);
    }
    {
        let mut c = NativeCall::new();
        c.push_entity(veh);
        c.push_bool(true);
        let _ = c.run(base, N_STOP_ALARM);
    }

    // 3. Unlock doors & clear Clone Key / immobilizer / hotwire flags.
    {
        let mut c = NativeCall::new();
        c.push_entity(veh);
        c.push_i32(1); // 1 = unlocked
        let _ = c.run(base, N_SET_DOORS_LOCKED);
    }
    for rva in [N_SET_NEEDS_KEYS, N_SET_NEVER_UNLOCKS, N_SET_HOTWIRE] {
        let mut c = NativeCall::new();
        c.push_entity(veh);
        c.push_bool(false);
        let _ = c.run(base, rva);
    }

    // 4. Clear stolen flag, mark player-owned, track position, prevent ambient despawn.
    {
        let mut c = NativeCall::new();
        c.push_entity(veh);
        c.push_bool(false);
        let _ = c.run(base, N_SET_IS_STOLEN);
    }
    {
        let mut c = NativeCall::new();
        c.push_entity(veh);
        c.push_bool(true);
        let _ = c.run(base, N_SET_OWNED_BY_PLAYER);
    }
    {
        let mut c = NativeCall::new();
        c.push_entity(veh);
        c.push_bool(true);
        let _ = c.run(base, N_TRACK_POS);
    }
    {
        let mut c = NativeCall::new();
        c.push_entity(veh);
        c.push_bool(true);
        c.push_bool(true);
        let _ = c.run(base, N_SET_MISSION_ENTITY);
    }

    // 5. Replace any prior personal-vehicle blip we created and attach a teal blip to this car.
    let mut old_blip = STATE
        .lock()
        .map(|mut s| std::mem::take(&mut s.blip))
        .unwrap_or(0);
    if old_blip != 0 {
        let mut rm = NativeCall::new();
        rm.push_u64((&mut old_blip as *mut i32) as usize as u64);
        let _ = rm.run(base, N_REMOVE_BLIP);
    }
    let mut add = NativeCall::new();
    add.push_u32(BLIP_STYLE_PERSONAL_VEHICLE);
    add.push_entity(veh);
    add.push_u32(0);
    add.push_i32(0);
    add.push_u64(0); // offset.xy
    add.push_u64(0); // offset.z
    add.push_bool(false);
    if add.run(base, N_BLIP_ADD_FOR_ENTITY) {
        let new_blip = add.returns.0[0] as u32 as i32;
        if new_blip != 0
            && let Ok(mut st) = STATE.lock()
        {
            st.blip = new_blip;
        }
    }
}

fn current_player_vehicle(base: usize) -> Option<[u64; 2]> {
    let mut me = NativeCall::new();
    if !me.run(base, N_PLAYER_PED) || (me.returns.0[0] | me.returns.0[1]) == 0 {
        return None;
    }
    let mut veh_in = NativeCall::new();
    veh_in.push_u64(me.returns.0[0]);
    veh_in.push_u64(me.returns.0[1]);
    veh_in.push_bool(false);
    if !veh_in.run(base, N_VEHICLE_IN) || (veh_in.returns.0[0] | veh_in.returns.0[1]) == 0 {
        return None;
    }
    Some([veh_in.returns.0[0], veh_in.returns.0[1]])
}

// ---- Script-thread tick entrypoint (called from gps.rs) --------------------

pub fn tick_script_thread() {
    if !PENDING_WORK.swap(false, Ordering::AcqRel) {
        return;
    }
    let base = TITLE_BASE.load(Ordering::Acquire);
    if base == 0 {
        return;
    }
    let (action, bypass_ctx) = {
        let Ok(mut st) = STATE.lock() else { return };
        let act = std::mem::replace(&mut st.pending, PendingAction::None);
        let ctx = if act == PendingAction::BypassToPool {
            st.bypass_ctx.take()
        } else {
            None
        };
        (act, ctx)
    };

    match action {
        PendingAction::None => {}
        PendingAction::RemoveTrackers => {
            let Some(veh) = current_player_vehicle(base) else {
                show_toast(
                    "REMOVE TRACKERS",
                    "Enter a vehicle first.",
                    [0.95, 0.72, 0.25, 0.95],
                );
                return;
            };
            strip_trackers(base, veh);
            crate::log("register_vehicle: trackers stripped from the current vehicle");
            show_toast(
                "TRACKERS REMOVED",
                "All anti-theft trackers stripped from this vehicle.",
                [0.25, 0.85, 0.78, 0.95],
            );
        }
        PendingAction::RegisterAuto => {
            let Some(veh) = current_player_vehicle(base) else {
                show_toast(
                    "REGISTER VEHICLE",
                    "Enter a vehicle first.",
                    [0.95, 0.72, 0.25, 0.95],
                );
                return;
            };

            claim_and_blip_vehicle(base, veh);

            let mut item_call = NativeCall::new();
            item_call.push_entity(veh);
            let veh_item = if item_call.run(base, N_GET_VEH_ITEM) {
                item_call.returns.0[0] as u32
            } else {
                0
            };
            if veh_item == 0 {
                crate::log("register_vehicle: vehicle claimed (no catalog vehicle item hash)");
                show_toast(
                    "VEHICLE CLAIMED",
                    "Tracker stripped & blip set (no garage item for this model).",
                    [0.25, 0.85, 0.78, 0.95],
                );
                return;
            }

            let Some(lucia) = get_lucia_inventory(base) else {
                crate::log("register_vehicle: Lucia inventory not ready; claimed live only");
                show_toast(
                    "VEHICLE CLAIMED",
                    "Tracker stripped & blip set (garage inventory not ready).",
                    [0.25, 0.85, 0.78, 0.95],
                );
                return;
            };

            let (garage_slot, pool_slot) = find_vehicle_slots(base, &lucia, veh_item);
            if let Some(target) = garage_slot {
                match commit_vehicle_to_slot(base, &lucia, veh, veh_item, &target) {
                    Ok(save_key) => {
                        crate::log(&format!(
                            "register_vehicle: registered item={veh_item:#x} into garage slot={:#x} prop={:#x} save_key={save_key:#x}",
                            target.slot_id, target.property_hash
                        ));
                        show_toast(
                            "VEHICLE REGISTERED",
                            "Saved to open garage space — Scooter Bros & blip active.",
                            [0.22, 0.88, 0.56, 0.95],
                        );
                    }
                    Err(reason) => {
                        crate::log(&format!(
                            "register_vehicle: garage commit failed ({reason}); claimed live only"
                        ));
                        show_toast(
                            "VEHICLE CLAIMED",
                            &format!("Tracker stripped & blip set (garage write: {reason})."),
                            [0.95, 0.72, 0.25, 0.95],
                        );
                    }
                }
            } else {
                crate::log(&format!(
                    "register_vehicle: no free garage space for item={veh_item:#x} (pool_bypass_available={})",
                    pool_slot.is_some()
                ));
                open_no_space_dialog(PendingBypass {
                    vehicle: veh,
                    veh_item,
                    pool_target: pool_slot,
                });
            }
        }
        PendingAction::BypassToPool => {
            let Some(ctx) = bypass_ctx else { return };
            let Some(target) = ctx.pool_target else {
                show_toast(
                    "VEHICLE CLAIMED",
                    "Scooter Bros pool unavailable; tracker stripped & blip active.",
                    [0.95, 0.72, 0.25, 0.95],
                );
                return;
            };
            let Some(lucia) = get_lucia_inventory(base) else {
                show_toast(
                    "VEHICLE CLAIMED",
                    "Garage inventory not ready; tracker stripped & blip active.",
                    [0.95, 0.72, 0.25, 0.95],
                );
                return;
            };
            match commit_vehicle_to_slot(base, &lucia, ctx.vehicle, ctx.veh_item, &target) {
                Ok(save_key) => {
                    crate::log(&format!(
                        "register_vehicle: bypassed garage limit into Scooter Bros pool item={:#x} save_key={save_key:#x}",
                        ctx.veh_item
                    ));
                    show_toast(
                        "REGISTERED (SPACE BYPASSED)",
                        "Added to Scooter Bros pool — tracker stripped & blip active.",
                        [0.25, 0.85, 0.95, 0.95],
                    );
                }
                Err(reason) => {
                    crate::log(&format!(
                        "register_vehicle: pool bypass failed ({reason}); claimed live only"
                    ));
                    show_toast(
                        "VEHICLE CLAIMED",
                        &format!("Pool bypass refused ({reason}); tracker stripped & blip active."),
                        [0.95, 0.72, 0.25, 0.95],
                    );
                }
            }
        }
    }
}

// ---- Dialog input handlers (keyboard + gamepad) ----------------------------

fn commit_dialog_choice(choice: usize) {
    close_dialog();
    if choice == 0 {
        if let Ok(mut st) = STATE.lock() {
            if st
                .bypass_ctx
                .as_ref()
                .is_some_and(|c| c.pool_target.is_some())
            {
                st.pending = PendingAction::BypassToPool;
                PENDING_WORK.store(true, Ordering::Release);
            } else {
                st.bypass_ctx = None;
                drop(st);
                show_toast(
                    "VEHICLE CLAIMED",
                    "No Scooter Bros pool container found; tracker stripped & blip active.",
                    [0.95, 0.72, 0.25, 0.95],
                );
                return;
            }
        }
        crate::gps::wake_script_tick();
    } else {
        if let Ok(mut st) = STATE.lock() {
            st.bypass_ctx = None;
        }
        show_toast(
            "VEHICLE CLAIMED",
            "Kept live claim only — tracker stripped & teal blip active.",
            [0.25, 0.85, 0.78, 0.95],
        );
    }
}

/// Filters keyboard keys while the No Garage Space dialog is open. Returns `true` if open/consumed.
pub fn filter_keyboard(held: &[u8]) -> bool {
    if !is_dialog_open() {
        return false;
    }
    let has = |vk: u8| held.contains(&vk);
    let up_now = has(0x26) || has(b'W');
    let down_now = has(0x28) || has(b'S');
    let enter_now = has(0x0D) || has(0x20);
    let esc_now = has(0x1B) || has(0x08);

    let mut chosen: Option<usize> = None;
    let mut cancelled = false;
    if let Ok(mut st) = STATE.lock()
        && let Some(dlg) = st.dialog.as_mut()
    {
        let up_edge = up_now && !dlg.kb_up_was_down;
        let down_edge = down_now && !dlg.kb_down_was_down;
        let enter_edge = enter_now && !dlg.kb_enter_was_down;
        let esc_edge = esc_now && !dlg.kb_esc_was_down;
        dlg.kb_up_was_down = up_now;
        dlg.kb_down_was_down = down_now;
        dlg.kb_enter_was_down = enter_now;
        dlg.kb_esc_was_down = esc_now;

        if up_edge || down_edge {
            dlg.cursor = 1 - dlg.cursor;
        } else if enter_edge {
            chosen = Some(dlg.cursor);
        } else if esc_edge {
            cancelled = true;
        }
    }
    if let Some(c) = chosen {
        commit_dialog_choice(c);
    } else if cancelled {
        commit_dialog_choice(1);
    }
    true
}

/// Filters gamepad buttons while the No Garage Space dialog is open. Returns `true` if open/consumed.
pub fn filter_pad(buttons: u32) -> bool {
    if !is_dialog_open() {
        return false;
    }
    let up_now = buttons & pad::UP != 0;
    let down_now = buttons & pad::DOWN != 0;
    let a_now = buttons & pad::A != 0;
    let b_now = buttons & pad::B != 0;

    let mut chosen: Option<usize> = None;
    let mut cancelled = false;
    if let Ok(mut st) = STATE.lock()
        && let Some(dlg) = st.dialog.as_mut()
    {
        let up_edge = up_now && !dlg.pad_up_was_down;
        let down_edge = down_now && !dlg.pad_down_was_down;
        let a_edge = a_now && !dlg.pad_a_was_down;
        let b_edge = b_now && !dlg.pad_b_was_down;
        dlg.pad_up_was_down = up_now;
        dlg.pad_down_was_down = down_now;
        dlg.pad_a_was_down = a_now;
        dlg.pad_b_was_down = b_now;

        if up_edge || down_edge {
            dlg.cursor = 1 - dlg.cursor;
        } else if a_edge {
            chosen = Some(dlg.cursor);
        } else if b_edge {
            cancelled = true;
        }
    }
    if let Some(c) = chosen {
        commit_dialog_choice(c);
    } else if cancelled {
        commit_dialog_choice(1);
    }
    true
}

// ---- Overlay rendering (No Garage Space dialog + status toast) -------------

fn draw_rect(ov: &Overlay, x: f32, y: f32, w: f32, h: f32, rgba: [f32; 4], radius: f32) {
    unsafe {
        (ov.rect)(
            ov.ctx, x, y, w, h, rgba[0], rgba[1], rgba[2], rgba[3], radius,
        )
    };
}

fn draw_text_px(ov: &Overlay, x: f32, y: f32, px: f32, rgba: [f32; 4], text: &str) {
    let mut base_w = 0.0f32;
    let mut base_h = 0.0f32;
    unsafe { (ov.measure)(ov.ctx, Utf8::new("Ag"), 1.0, &mut base_w, &mut base_h) };
    let scale = if base_h > 1.0 { px / base_h } else { px / 16.0 };
    unsafe {
        (ov.text)(
            ov.ctx,
            x,
            y,
            Utf8::new(text),
            scale,
            rgba[0],
            rgba[1],
            rgba[2],
            rgba[3],
            0,
        );
    }
}

pub fn draw_overlay(ov: &Overlay) {
    if ov.width <= 0.0 || ov.height <= 0.0 {
        return;
    }
    let s = (ov.height / 1080.0).clamp(0.7, 2.2);

    // 1. Interactive No Garage Space modal dialog.
    if is_dialog_open() {
        crate::platform_input::keep_overlay_blocked();
        let ptr = crate::platform_input::pointer_state(ov.width, ov.height);

        let w = 540.0 * s;
        let h = 236.0 * s;
        let x = (ov.width - w) * 0.5;
        let y = (ov.height - h) * 0.5;
        let btn_x = x + 22.0 * s;
        let btn_w = w - 44.0 * s;
        let btn_h = 38.0 * s;
        let btn0_y = y + 110.0 * s;
        let btn1_y = y + 156.0 * s;

        let mut clicked_choice: Option<usize> = None;
        let (cursor, has_pool) = {
            let Ok(mut st) = STATE.lock() else { return };
            let Some(dlg) = st.dialog.as_mut() else {
                return;
            };
            if let Some((mx, my, lmb, _)) = ptr {
                let clicked = lmb && !dlg.mouse_lmb_was_down;
                dlg.mouse_lmb_was_down = lmb;
                if mx >= btn_x && mx <= btn_x + btn_w {
                    if my >= btn0_y && my <= btn0_y + btn_h {
                        dlg.cursor = 0;
                        if clicked {
                            clicked_choice = Some(0);
                        }
                    } else if my >= btn1_y && my <= btn1_y + btn_h {
                        dlg.cursor = 1;
                        if clicked {
                            clicked_choice = Some(1);
                        }
                    }
                }
            }
            (dlg.cursor, dlg.has_pool_target)
        };

        if let Some(c) = clicked_choice {
            commit_dialog_choice(c);
            return;
        }

        // Backdrop & panel
        draw_rect(
            ov,
            0.0,
            0.0,
            ov.width,
            ov.height,
            [0.0, 0.0, 0.0, 0.45],
            0.0,
        );
        draw_rect(ov, x, y, w, h, [0.055, 0.067, 0.094, 0.96], 6.0 * s);
        draw_rect(ov, x, y, w, 3.0 * s, [0.95, 0.65, 0.18, 0.98], 0.0);

        draw_text_px(
            ov,
            x + 22.0 * s,
            y + 20.0 * s,
            20.0 * s,
            [0.98, 0.78, 0.30, 1.0],
            "NO FREE GARAGE SPACE",
        );
        draw_text_px(
            ov,
            x + 22.0 * s,
            y + 52.0 * s,
            14.5 * s,
            [0.86, 0.89, 0.94, 0.95],
            "All owned garages are full (or none unlocked yet).",
        );
        draw_text_px(
            ov,
            x + 22.0 * s,
            y + 74.0 * s,
            14.0 * s,
            [0.68, 0.74, 0.84, 0.92],
            "Vehicle is claimed with tracker stripped & teal map blip.",
        );

        let opt0 = if has_pool {
            "Bypass Space Limit (Register to Scooter Bros Pool)"
        } else {
            "Bypass Unavailable (No Pool Storage Found)"
        };
        let opt1 = "Keep Claimed Only (Do Not Write Garage Inventory)";

        for (idx, (by, label)) in [(btn0_y, opt0), (btn1_y, opt1)].into_iter().enumerate() {
            let sel = cursor == idx;
            let bg = if sel {
                if idx == 0 && has_pool {
                    [0.09, 0.30, 0.46, 0.95]
                } else {
                    [0.16, 0.21, 0.30, 0.95]
                }
            } else {
                [0.09, 0.11, 0.15, 0.88]
            };
            let fg = if idx == 0 && !has_pool {
                [0.52, 0.56, 0.62, 0.90]
            } else if sel {
                [1.0, 1.0, 1.0, 1.0]
            } else {
                [0.78, 0.82, 0.88, 0.95]
            };
            draw_rect(ov, btn_x, by, btn_w, btn_h, bg, 4.0 * s);
            if sel {
                draw_rect(ov, btn_x, by, 3.5 * s, btn_h, [0.22, 0.82, 1.0, 1.0], 0.0);
            }
            draw_text_px(ov, btn_x + 14.0 * s, by + 10.5 * s, 15.0 * s, fg, label);
        }

        draw_text_px(
            ov,
            x + 22.0 * s,
            y + h - 24.0 * s,
            12.5 * s,
            [0.58, 0.64, 0.74, 0.90],
            "Up/Down or Click: Choose   |   Enter / A: Confirm   |   Esc / B: Keep Claimed",
        );
        return;
    }

    // 2. Non-blocking bottom-center status toast.
    let toast = {
        let Ok(mut st) = STATE.lock() else { return };
        if st.toast.as_ref().is_some_and(|t| Instant::now() >= t.until) {
            st.toast = None;
        }
        st.toast
            .as_ref()
            .map(|t| (t.title.clone(), t.detail.clone(), t.accent))
    };
    if let Some((title, detail, accent)) = toast {
        let w = 500.0 * s;
        let h = 62.0 * s;
        let x = (ov.width - w) * 0.5;
        let y = ov.height - h - 42.0 * s;
        draw_rect(ov, x, y, w, h, [0.055, 0.067, 0.094, 0.90], 5.0 * s);
        draw_rect(ov, x, y, 4.0 * s, h, accent, 0.0);
        draw_text_px(ov, x + 16.0 * s, y + 10.0 * s, 15.5 * s, accent, &title);
        draw_text_px(
            ov,
            x + 16.0 * s,
            y + 33.0 * s,
            13.5 * s,
            [0.88, 0.91, 0.96, 0.95],
            &detail,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guid_word_swap_is_involution() {
        let internal = [0x1122_3344_5566_7788u64, 0x99AA_BBCC_DDEE_FF00u64];
        let script = internal_to_script_guid(internal);
        assert_eq!(script, [0x5566_7788_1122_3344u64, 0xDDEE_FF00_99AA_BBCCu64]);
        assert_eq!(script_to_internal_guid(script), internal);
    }

    #[test]
    fn classifies_garage_pool_impound_and_exclusive_containers() {
        // Garage slot under property_storage extracts the property hash.
        let prop_hash = 0x7225_4FB4;
        assert_eq!(
            classify_ancestors(
                SLOT_GARAGE,
                &[
                    (0x1111_1111, SLOT_GARAGE),
                    (0x2222_2222, 0x3333_3333),
                    (prop_hash, SLOT_PROPERTY),
                    (HASH_PROPERTY_STORAGE, 0),
                ],
            ),
            SlotKind::Garage {
                property_hash: prop_hash
            }
        );

        // Scooter Bros pool container.
        assert_eq!(
            classify_ancestors(0, &[(HASH_POOL_STORAGE, 0)]),
            SlotKind::Pool
        );

        // Impound & exclusive storage are skipped.
        assert_eq!(
            classify_ancestors(
                SLOT_GARAGE,
                &[(0x1111_1111, SLOT_GARAGE), (HASH_IMPOUND_STORAGE, 0)],
            ),
            SlotKind::Skip
        );
        assert_eq!(
            classify_ancestors(0, &[(HASH_EXCLUSIVE_STORAGE, 0)]),
            SlotKind::Skip
        );
    }

    #[test]
    fn fresh_serial_avoids_collisions_and_is_positive() {
        let existing = [0x1000, 0x1001, 0x5A3C_91E7];
        let s = pick_fresh_serial(&existing, 0);
        assert!(s > 0);
        assert!(!existing.contains(&s));
    }
}
