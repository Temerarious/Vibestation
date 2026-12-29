//! Live in-game console bridge (VISE ABI 1.6, title build 1.0.2.1).
//!
//! Hooks the inner implementations of the DataBinding / UIEvents / UIApps
//! natives used by the living-room gaming console (avoiding collision with
//! VISE's own phone hooks on `0x044CCEE0` / `0x044CC9A0`), and uses the
//! engine's DataBinding SwissTable (`0x09E24948`) + handle resolver
//! (`0x01540FD0`) so we always resolve the **current post-GC address** of
//! `0x40fb610f` and `0x5c5fc365` after the title's script VM promotes them out
//! of the young/nursery heap.
//!
//! Verified layout of `0x40fb610f` (`class_hash = 0x7b494d3a`, 1.0.2.1):
//! - `+0x00`: `klass` (`class_hash` at `klass + 0x18 == 0x7b494d3a`)
//! - `+0x18`: pointer to `0x5c5fc365` (`_renderTargetId: i32` at `+0x10`)
//! - `+0x20`: `u64` (`0x31d13f0d`) currently selected game TXD/asset key
//! - `+0x28`: `u64` (`0x68cc4797`)
//! - `+0x30..+0x33`: 4 `u8` flags (`0x0a9105e0`, `0x37c85c49`, `0x04a09185`, `0xb62c233a`)
//! - `+0x34..+0x48`: 6 `u32` fields (`0x9ef3d444`, `0x80a91158`, `0x61fd1887`,
//!   `0x73dbbc44`, `0x578e62c9`, `0xaab99e01`)

use std::{
    ffi::c_void,
    fs::OpenOptions,
    io::Write as _,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, Ordering},
        Mutex, OnceLock,
    },
};

use crate::ffi::{self, Handle, HookDesc, HostApi, StrView, TargetImageInfo};

/// Expected game build for the hardcoded RVAs below.
const TARGET_BUILD: &str = "1.0.2.1";

/// In-game console UIApp hash (`UIAPPS::_SET_UIAPP_EVENT_HANDLER`).
pub const CONSOLE_UIAPP_HASH: u32 = 0x4be4_6800;
/// Root console DataBinding object (`DATABINDING::_REGISTER_OBJECT`).
pub const CONSOLE_OBJ_HASH: u32 = 0x40fb_610f;
/// Console render-target DataBinding wrapper (`DATABINDING::_REGISTER_OBJECT`).
pub const CONSOLE_RT_OBJ_HASH: u32 = 0x5c5f_c365;

/// Verified class hashes (at `klass + 0x18`) for 1.0.2.1 console objects.
pub const CONSOLE_OBJ_CLASS_HASH: u32 = 0x7b49_4d3a;
pub const CONSOLE_RT_CLASS_HASH: u32 = 0x8028_4629;
pub const CONSOLE_GAME_ENTRY_CLASS_HASH: u32 = 0x411b_40cf;

/// Verified 1.0.2.1 stock console game keys (in carousel order 0, 1, 2).
pub const STOCK_GAME_KEYS: [u64; 3] = [
    0x608b_f472_bbeb_df5a,
    0x50b4_807a_c9c0_4456,
    0x28fc_cff5_c16f_ee70,
];

/// Verified offsets inside `0x40fb610f`, `0x5c5fc365`, and the game catalog array.
const OFF_OBJ_RT_PTR: u64 = 0x18;
const OFF_OBJ_SELECTED_KEY: u64 = 0x20; // field 0x31d13f0d
const OFF_RT_ID: u64 = 0x10; // field 0x25925cd0 (_renderTargetId)
const OFF_GAME_ARRAY_HINT: u64 = 0x228;
const GAME_ARRAY_HEADER_SIZE: u64 = 0x28;
const GAME_ENTRY_STRIDE: u32 = 0x30;
const GAME_ENTRY_OFF_KEY: u64 = 0x20;
const GAME_ENTRY_OFF_TAG: u64 = 0x28;
const MAX_GAME_ENTRIES: usize = 32;

// --- Verified 1.0.2.1 RVAs and prologues (game_scarlett_master.exe) ----------

/// Inner implementation called by `DATABINDING::_REGISTER_OBJECT` (`0x044CCEE0`).
const RVA_REGISTER_OBJECT_IMPL: u64 = 0x059D_4340;
const PROLOGUE_REGISTER_OBJECT_IMPL: &[u8] = &[0x41, 0x57, 0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x70];

/// Inner implementation called by `UIAPPS::_SET_UIAPP_EVENT_HANDLER` (`0x044CD200`).
const RVA_SET_UIAPP_EVENT_HANDLER_IMPL: u64 = 0x044D_0F10;
const PROLOGUE_SET_UIAPP_EVENT_HANDLER_IMPL: &[u8] = &[0x41, 0x56, 0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x48];

/// Inner implementation called by `UIEVENTS::_EVENTS_UI_NOTIFY_FIELD_CHANGED` (`0x044CC9A0`).
const RVA_NOTIFY_FIELD_IMPL: u64 = 0x0151_7F10;
const PROLOGUE_NOTIFY_FIELD_IMPL: &[u8] = &[0x56, 0x57, 0x53, 0x48, 0x83, 0xEC, 0x30, 0x48, 0x89, 0xCE];

/// Inner implementation called by `PLAYER::_ADD_INTERACTION_OPTION` (`0x044FBFC0`).
const RVA_ADD_INTERACTION_OPTION_IMPL: u64 = 0x016F_7D10;
const PROLOGUE_ADD_INTERACTION_OPTION_IMPL: &[u8] = &[0x56, 0x57, 0x48, 0x83, 0xEC, 0x28, 0x89, 0xD7];

/// Console interaction option hashes (`trace-1797427722.jsonl` seq 7549..7576).
const CONSOLE_OPT_HASHES: [u32; 4] = [0xba16_1076, 0xc914_5053, 0x4c05_9837, 0x7576_ae41];
/// Option 2 (`0x4c059837`) is the console `PLAY` prompt.
const CONSOLE_OPT_PLAY_HASH: u32 = 0x4c05_9837;

/// DataBinding SwissTable registry + GC-safe UI handle resolver (verified in VISE 0.6.2).
const RVA_BINDING_TABLE: u64 = 0x09E2_4948;
const RVA_BINDING_TABLE_REF: u64 = 0x01A1_B1D8;
const BYTES_BINDING_TABLE_REF: &[u8] = &[0x8B, 0x05, 0x6A, 0x97, 0x40, 0x08, 0x4C, 0x8B, 0x35, 0x6B, 0x97, 0x40, 0x08];
const RVA_RESOLVE_BINDING: u64 = 0x0154_0FD0;
const BYTES_RESOLVE_BINDING: &[u8] = &[0x56, 0x48, 0x83, 0xEC, 0x30, 0x85, 0xC9, 0x0F, 0x84, 0x8D, 0x00, 0x00, 0x00, 0x89, 0xCE];

type RegisterObjectFn = unsafe extern "C" fn(name_hash: u32, object_slot: *mut u64);
type SetUiappEventHandlerFn = unsafe extern "C" fn(uiapp_hash: u32, event_type: u32, handler_ptr: u64);
type NotifyFieldFn = unsafe extern "C" fn(field_ptr: u64);
type AddInteractionOptionFn = unsafe extern "C" fn(group_handle: u32, option_hash: u32) -> u32;
type ResolveBindingFn = unsafe extern "C" fn(handle: u32) -> *mut c_void;

static ORIG_REGISTER_OBJECT: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static ORIG_SET_UIAPP_EVENT_HANDLER: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static ORIG_NOTIFY_FIELD: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static ORIG_ADD_INTERACTION_OPTION: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static PLAY_OPT_HANDLE: AtomicU32 = AtomicU32::new(0);
static CONSOLE_GROUP_HANDLE: AtomicU32 = AtomicU32::new(0);

static BINDING_REGISTRY_ADDR: AtomicU64 = AtomicU64::new(0);
static RESOLVE_BINDING_PTR: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

static ACTIVE: AtomicBool = AtomicBool::new(false);
static CONSOLE_OBJ_ADDR: AtomicU64 = AtomicU64::new(0);
static CONSOLE_RT_OBJ_ADDR: AtomicU64 = AtomicU64::new(0);
static STATE_GEN: AtomicU32 = AtomicU32::new(0);
static LOG_LINES_THIS_OPEN: AtomicU32 = AtomicU32::new(0);
const NO_INDEX: u32 = u32::MAX;
static LAST_STOCK_IDX: AtomicU32 = AtomicU32::new(NO_INDEX);
static ACTIVE_EMU_IDX: AtomicU32 = AtomicU32::new(NO_INDEX);
static EMU_COUNT: AtomicU32 = AtomicU32::new(0);
static PENDING_EMU_CARD: AtomicU32 = AtomicU32::new(NO_INDEX);
static TV_PLACEHOLDER_KEY: AtomicU64 = AtomicU64::new(0);

const MAX_LOG_LINES_PER_OPEN: u32 = 256;

/// One stock game entry parsed from the console's `0x30`-byte `ScriptArray`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StockGame {
    pub index: usize,
    pub key: u64,
    pub tag: u32,
}

/// All 12 registered scalar fields on `0x40fb610f` (`+0x20..=+0x48`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ConsoleFields {
    f20_selected_key: u64,
    f28_u64: u64,
    f30_u8: [u8; 4],
    f34_u32: [u32; 6],
}

/// Live snapshot of the in-game living-room console, polled on `on_tick`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConsoleSnapshot {
    pub open: bool,
    pub render_target: i32,
    pub selected_key: u64,
    pub selected_index: Option<usize>,
    pub active_emu_index: Option<usize>,
    pub play_option_handle: u32,
    pub group_handle: u32,
    pub stock_games: Vec<StockGame>,
}

struct BridgeState {
    traces_dir: PathBuf,
    snapshot: ConsoleSnapshot,
    last_fields: Option<ConsoleFields>,
    last_obj_addr: u64,
    last_published_gen: u32,
    pending_notice: Option<String>,
}

static STATE: OnceLock<Mutex<BridgeState>> = OnceLock::new();

pub struct InstalledHooks {
    handles: Vec<Handle>,
}

impl InstalledHooks {
    pub fn uninstall(self, host: *const HostApi) {
        ACTIVE.store(false, Ordering::Release);
        CONSOLE_OBJ_ADDR.store(0, Ordering::Release);
        CONSOLE_RT_OBJ_ADDR.store(0, Ordering::Release);
        BINDING_REGISTRY_ADDR.store(0, Ordering::Release);
        RESOLVE_BINDING_PTR.store(std::ptr::null_mut(), Ordering::Release);
        if host.is_null() {
            return;
        }
        // SAFETY: host pointer is valid for the duration of shutdown.
        unsafe {
            if let Some(h16) = ffi::as_v16(host) {
                if let Some(unreg) = h16.unregister_hook {
                    for handle in self.handles {
                        let _ = unreg(h16.v14.ctx, handle);
                    }
                }
            }
        }
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn write_log_line(traces_dir: &Path, line: &str) {
    let n = LOG_LINES_THIS_OPEN.fetch_add(1, Ordering::AcqRel);
    if n >= MAX_LOG_LINES_PER_OPEN {
        return;
    }
    let _ = std::fs::create_dir_all(traces_dir);
    let path = traces_dir.join("console-events.log");
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "[t={}] {line}", now_secs());
    }
}

fn log_event_line(line: &str) {
    let Some(lock) = STATE.get() else { return };
    let Ok(st) = lock.lock() else { return };
    write_log_line(&st.traces_dir, line);
}

/// Murmur3 fmix32 used by the engine's DataBinding SwissTable.
fn mix_binding_hash(mut hash: u32) -> u32 {
    hash = (hash ^ (hash >> 16)).wrapping_mul(0x85EB_CA6B);
    hash = (hash ^ (hash >> 13)).wrapping_mul(0xC2B2_AE35);
    hash ^ (hash >> 16)
}

/// Resolves the current (GC-safe) VM object pointer for a registered
/// `DATABINDING` name hash by probing the engine's SwissTable at `0x9E24948`
/// and calling `resolve_binding` (`0x1540FD0`).
fn resolve_binding_object(name_hash: u32, expected_class_hash: u32) -> Option<u64> {
    let registry = BINDING_REGISTRY_ADDR.load(Ordering::Acquire);
    let resolve_ptr = RESOLVE_BINDING_PTR.load(Ordering::Acquire);
    if registry == 0 || resolve_ptr.is_null() {
        return None;
    }
    let groups = crate::probe::read_u32(registry)?;
    if groups == 0 || groups > 4096 || (groups & (groups - 1)) != 0 {
        return None;
    }
    let storage = crate::probe::read_u64(registry.wrapping_add(8))?;
    if storage == 0 {
        return None;
    }

    let hash = mix_binding_hash(name_hash);
    let tag = (hash & 0x7F) as u8;
    for probe in 0..groups {
        let index = ((hash >> 7).wrapping_add(probe)) & (groups - 1);
        let group = storage.wrapping_add((index as u64) * 0x190);
        let mut has_empty = false;
        for slot in 0u64..16 {
            let ctrl = crate::probe::read_u8(group.wrapping_add(slot))?;
            if ctrl == 0x80 {
                has_empty = true;
            }
            if ctrl != tag {
                continue;
            }
            let entry = group.wrapping_add(0x10).wrapping_add(slot * 0x18);
            let key = crate::probe::read_u32(entry)?;
            if key != name_hash {
                continue;
            }
            let binding = crate::probe::read_u64(entry.wrapping_add(8))?;
            if binding == 0 {
                return None;
            }
            let handle = crate::probe::read_u32(binding.wrapping_add(0x4C0))?;
            if (handle & 0x8000_000F) != 0x8000_0002 {
                return None;
            }
            let class_id = crate::probe::read_u32(binding.wrapping_add(0x4C8))?;
            if class_id != expected_class_hash {
                return None;
            }
            // SAFETY: `resolve_ptr` was signature-verified at `0x1540FD0` on build 1.0.2.1.
            let resolve: ResolveBindingFn = unsafe { std::mem::transmute(resolve_ptr) };
            let object = unsafe { resolve(handle) } as u64;
            if object == 0 {
                return None;
            }
            let klass = crate::probe::read_u64(object)?;
            let live_class = crate::probe::read_u32(klass.wrapping_add(0x18))?;
            return (live_class == expected_class_hash).then_some(object);
        }
        if has_empty {
            break;
        }
    }
    None
}

fn read_console_fields(obj_ptr: u64) -> Option<ConsoleFields> {
    let f20 = crate::probe::read_u64(obj_ptr.wrapping_add(0x20))?;
    let f28 = crate::probe::read_u64(obj_ptr.wrapping_add(0x28))?;
    let f30 = [
        crate::probe::read_u8(obj_ptr.wrapping_add(0x30))?,
        crate::probe::read_u8(obj_ptr.wrapping_add(0x31))?,
        crate::probe::read_u8(obj_ptr.wrapping_add(0x32))?,
        crate::probe::read_u8(obj_ptr.wrapping_add(0x33))?,
    ];
    let f34 = [
        crate::probe::read_u32(obj_ptr.wrapping_add(0x34))?,
        crate::probe::read_u32(obj_ptr.wrapping_add(0x38))?,
        crate::probe::read_u32(obj_ptr.wrapping_add(0x3C))?,
        crate::probe::read_u32(obj_ptr.wrapping_add(0x40))?,
        crate::probe::read_u32(obj_ptr.wrapping_add(0x44))?,
        crate::probe::read_u32(obj_ptr.wrapping_add(0x48))?,
    ];
    Some(ConsoleFields { f20_selected_key: f20, f28_u64: f28, f30_u8: f30, f34_u32: f34 })
}

fn format_field_diff(prev: ConsoleFields, cur: ConsoleFields) -> String {
    let mut parts = Vec::new();
    if prev.f20_selected_key != cur.f20_selected_key {
        parts.push(format!("+0x20(0x31d13f0d)={:#018x}", cur.f20_selected_key));
    }
    if prev.f28_u64 != cur.f28_u64 {
        parts.push(format!("+0x28(0x68cc4797)={:#018x}", cur.f28_u64));
    }
    const U8_NAMES: [&str; 4] = ["+0x30(0x0a9105e0)", "+0x31(0x37c85c49)", "+0x32(0x04a09185)", "+0x33(0xb62c233a)"];
    for i in 0..4 {
        if prev.f30_u8[i] != cur.f30_u8[i] {
            parts.push(format!("{}={}", U8_NAMES[i], cur.f30_u8[i]));
        }
    }
    const U32_NAMES: [&str; 6] = [
        "+0x34(0x9ef3d444)",
        "+0x38(0x80a91158)",
        "+0x3c(0x61fd1887)",
        "+0x40(0x73dbbc44)",
        "+0x44(0x578e62c9)",
        "+0x48(0xaab99e01)",
    ];
    for i in 0..6 {
        if prev.f34_u32[i] != cur.f34_u32[i] {
            parts.push(format!("{}={:#010x}", U32_NAMES[i], cur.f34_u32[i]));
        }
    }
    parts.join(" ")
}

/// Reads the stock 3-game `ScriptArray` near `obj + 0x228`, verifying its
/// stride (`0x30`) and element class hash (`0x411b40cf`) before trusting it.
fn read_stock_games(obj_ptr: u64) -> Vec<StockGame> {
    if obj_ptr == 0 {
        return Vec::new();
    }
    let arr = obj_ptr.wrapping_add(OFF_GAME_ARRAY_HINT);
    let count = crate::probe::read_u32(arr.wrapping_add(0x08)).unwrap_or(0);
    let cap = crate::probe::read_u32(arr.wrapping_add(0x0C)).unwrap_or(0);
    let stride = crate::probe::read_u32(arr.wrapping_add(0x10)).unwrap_or(0);
    let elem_klass = crate::probe::read_u64(arr.wrapping_add(0x20)).unwrap_or(0);
    let elem_hash = crate::probe::read_u32(elem_klass.wrapping_add(0x18)).unwrap_or(0);

    if stride != GAME_ENTRY_STRIDE
        || elem_hash != CONSOLE_GAME_ENTRY_CLASS_HASH
        || count == 0
        || count > cap
        || count as usize > MAX_GAME_ENTRIES
    {
        return Vec::new();
    }

    let mut out = Vec::with_capacity(count as usize);
    let data = arr.wrapping_add(GAME_ARRAY_HEADER_SIZE);
    for i in 0..(count as usize) {
        let entry = data.wrapping_add((i as u64) * (GAME_ENTRY_STRIDE as u64));
        let key = crate::probe::read_u64(entry.wrapping_add(GAME_ENTRY_OFF_KEY)).unwrap_or(0);
        let tag = crate::probe::read_u32(entry.wrapping_add(GAME_ENTRY_OFF_TAG)).unwrap_or(0);
        out.push(StockGame { index: i, key, tag });
    }
    out
}

fn find_selected_index(games: &[StockGame], key: u64) -> Option<usize> {
    if key == 0 {
        return None;
    }
    if let Some(pos) = games.iter().position(|g| g.key == key) {
        return Some(pos);
    }
    STOCK_GAME_KEYS.iter().position(|&k| k == key)
}

/// Sets how many emulators participate in the living-room TV carousel.
/// Dashboard textures are streamed on demand through the 3-slot ring buffer so
/// VIbeStation5 never exhausts VISE's 16-slot `TxdStore` picture table.
pub fn set_emulator_count(count: usize) {
    EMU_COUNT.store(count as u32, Ordering::Release);
}

/// Records the most recent live TV texture key so `detour_notify_field` can
/// immediately hold the TV on an emulator frame (no stock flash) while `on_tick`
/// swaps in the newly selected emulator's pre-rendered dashboard.
pub fn set_tv_placeholder_key(key: u64) {
    TV_PLACEHOLDER_KEY.store(key, Ordering::Release);
}

/// Consumes any pending emulator card selection queued by `detour_notify_field`.
pub fn take_pending_emu_card() -> Option<usize> {
    let raw = PENDING_EMU_CARD.swap(NO_INDEX, Ordering::AcqRel);
    (raw != NO_INDEX).then_some(raw as usize)
}

/// Pure transition helper for the combined 3-stock + N-emulator TV carousel.
/// Returns `next_active_emu` (`NO_INDEX` when on a stock console game).
fn step_carousel_idx(prev_stock: u32, in_stock: u32, cur_emu: u32, emu_count: usize) -> u32 {
    if emu_count == 0 || prev_stock > 2 || in_stock > 2 || prev_stock == in_stock {
        return cur_emu;
    }
    let step = (in_stock + 3 - prev_stock) % 3; // 1 = Next, 2 = Prev
    if cur_emu == NO_INDEX {
        if prev_stock == 2 && in_stock == 0 {
            return 0;
        }
        if prev_stock == 0 && in_stock == 2 {
            return (emu_count - 1) as u32;
        }
        return NO_INDEX;
    }
    let idx = cur_emu as usize;
    if step == 1 {
        if idx + 1 < emu_count {
            return (idx + 1) as u32;
        }
        return NO_INDEX;
    }
    if step == 2 {
        if idx > 0 {
            return (idx - 1) as u32;
        }
        return NO_INDEX;
    }
    cur_emu
}

#[cfg(test)]
fn step_carousel(prev_stock: u32, in_stock: u32, cur_emu: u32, emu_keys: &[u64]) -> (u32, Option<u64>) {
    let next = step_carousel_idx(prev_stock, in_stock, cur_emu, emu_keys.len());
    let key = (next != NO_INDEX).then(|| emu_keys[next as usize]);
    (next, key)
}

/// Writes a 64-bit `TiledTextureId` key directly into `0x40fb610f + 0x20`
/// (`field 0x31d13f0d`) and notifies the UI via `UIEVENTS::_EVENTS_UI_NOTIFY_FIELD_CHANGED`.
///
/// Must be called on the game's script thread (e.g. from `on_tick`).
pub fn set_tv_texture_key(key: u64, active_emu: Option<usize>) -> bool {
    set_tv_texture_key_inner(key, active_emu, true)
}

/// Same as [`set_tv_texture_key`], without writing to `console-events.log`
/// (used for 60Hz live emulation frames and interactive TV menu updates).
pub fn set_tv_texture_key_quiet(key: u64, active_emu: Option<usize>) -> bool {
    set_tv_texture_key_inner(key, active_emu, false)
}

fn set_tv_texture_key_inner(key: u64, active_emu: Option<usize>, log_event: bool) -> bool {
    if !ACTIVE.load(Ordering::Acquire) || key == 0 {
        return false;
    }
    let Some(obj) = resolve_binding_object(CONSOLE_OBJ_HASH, CONSOLE_OBJ_CLASS_HASH) else {
        return false;
    };
    let notify_ptr = ORIG_NOTIFY_FIELD.load(Ordering::Acquire);
    if notify_ptr.is_null() {
        return false;
    }
    ACTIVE_EMU_IDX.store(active_emu.map(|i| i as u32).unwrap_or(NO_INDEX), Ordering::Release);
    let field_addr = obj.wrapping_add(OFF_OBJ_SELECTED_KEY);
    // SAFETY: `obj` was just resolved through the live DataBinding registry on
    // the script thread with verified class `0x7b494d3a`; `+0x20` is `u64`
    // field `0x31d13f0d`, and `notify_ptr` is the verified trampoline for
    // `UIEVENTS::_EVENTS_UI_NOTIFY_FIELD_CHANGED`.
    unsafe {
        std::ptr::write_volatile(field_addr as *mut u64, key);
        let notify: NotifyFieldFn = std::mem::transmute(notify_ptr);
        notify(field_addr);
    }
    if log_event {
        log_event_line(&format!("SET_TV_KEY obj={obj:#x} key={key:#018x} emu={active_emu:?}"));
    }
    true
}

fn field_name_for_offset(off: u64) -> &'static str {
    match off {
        0x18 => "rt_obj",
        0x20 => "0x31d13f0d(selected_key)",
        0x28 => "0x68cc4797",
        0x30 => "0x0a9105e0(u8)",
        0x31 => "0x37c85c49(u8)",
        0x32 => "0x04a09185(u8)",
        0x33 => "0xb62c233a(u8)",
        0x34 => "0x9ef3d444(u32)",
        0x38 => "0x80a91158(u32)",
        0x3c => "0x61fd1887(u32)",
        0x40 => "0x73dbbc44(u32)",
        0x44 => "0x578e62c9(u32)",
        0x48 => "0xaab99e01(u32)",
        _ => "unknown",
    }
}

/// Polled from `on_tick`. Uses the GC-safe DataBinding registry resolver so
/// nursery->old-heap moves never break tracking, diffs all 12 scalar fields on
/// `0x40fb610f`, and returns `Some(snapshot)` whenever console state changes.
pub fn poll_state() -> Option<ConsoleSnapshot> {
    if !ACTIVE.load(Ordering::Acquire) {
        return None;
    }
    let lock = STATE.get()?;
    let mut st = lock.lock().ok()?;

    let live_obj = resolve_binding_object(CONSOLE_OBJ_HASH, CONSOLE_OBJ_CLASS_HASH);
    let live_rt = resolve_binding_object(CONSOLE_RT_OBJ_HASH, CONSOLE_RT_CLASS_HASH).or_else(|| {
        let obj = live_obj?;
        let p = crate::probe::read_u64(obj.wrapping_add(OFF_OBJ_RT_PTR))?;
        let klass = crate::probe::read_u64(p)?;
        let ch = crate::probe::read_u32(klass.wrapping_add(0x18))?;
        (ch == CONSOLE_RT_CLASS_HASH).then_some(p)
    });

    if let Some(obj) = live_obj {
        CONSOLE_OBJ_ADDR.store(obj, Ordering::Release);
        if st.last_obj_addr != 0 && st.last_obj_addr != obj {
            write_log_line(&st.traces_dir, &format!("GC_MOVED 0x40fb610f {:#x} -> {:#x}", st.last_obj_addr, obj));
        }
        st.last_obj_addr = obj;
    }
    if let Some(rt) = live_rt {
        CONSOLE_RT_OBJ_ADDR.store(rt, Ordering::Release);
    }

    let rt_id = live_rt
        .and_then(|rt| crate::probe::read_u32(rt.wrapping_add(OFF_RT_ID)).map(|v| v as i32))
        .unwrap_or(-1);
    let is_open = live_obj.is_some() && rt_id > 0;

    let prev = st.snapshot.clone();
    if is_open {
        let obj = live_obj.unwrap();
        if !st.snapshot.open {
            write_log_line(
                &st.traces_dir,
                &format!("POLL open=true obj={obj:#x} rt={:#x} rt_id={rt_id}", live_rt.unwrap_or(0)),
            );
        }
        st.snapshot.open = true;
        st.snapshot.render_target = rt_id;
        if st.snapshot.stock_games.is_empty() {
            let games = read_stock_games(obj);
            if !games.is_empty() {
                st.snapshot.stock_games = games;
            }
        }
        if let Some(fields) = read_console_fields(obj) {
            if let Some(old) = st.last_fields {
                if old != fields {
                    let diff = format_field_diff(old, fields);
                    write_log_line(&st.traces_dir, &format!("FIELDS_CHANGED {diff}"));
                }
            } else {
                write_log_line(
                    &st.traces_dir,
                    &format!(
                        "FIELDS_INIT +0x20={:#018x} +0x28={:#018x} u8={:?} u32=[{:#x},{:#x},{:#x},{:#x},{:#x},{:#x}]",
                        fields.f20_selected_key,
                        fields.f28_u64,
                        fields.f30_u8,
                        fields.f34_u32[0],
                        fields.f34_u32[1],
                        fields.f34_u32[2],
                        fields.f34_u32[3],
                        fields.f34_u32[4],
                        fields.f34_u32[5],
                    ),
                );
            }
            st.last_fields = Some(fields);
            st.snapshot.selected_key = fields.f20_selected_key;
            st.snapshot.selected_index = find_selected_index(&st.snapshot.stock_games, fields.f20_selected_key);
            let emu_raw = ACTIVE_EMU_IDX.load(Ordering::Acquire);
            st.snapshot.active_emu_index = if emu_raw != NO_INDEX { Some(emu_raw as usize) } else { None };
            st.snapshot.play_option_handle = PLAY_OPT_HANDLE.load(Ordering::Acquire);
            st.snapshot.group_handle = CONSOLE_GROUP_HANDLE.load(Ordering::Acquire);
        }
    } else if st.snapshot.open {
        write_log_line(
            &st.traces_dir,
            &format!("POLL open=false live_obj={} rt_id={rt_id}", live_obj.is_some()),
        );
        st.snapshot.open = false;
        st.snapshot.render_target = -1;
        st.snapshot.active_emu_index = None;
        st.snapshot.play_option_handle = 0;
        st.snapshot.group_handle = 0;
        st.last_fields = None;
        st.last_obj_addr = 0;
        CONSOLE_OBJ_ADDR.store(0, Ordering::Release);
        CONSOLE_RT_OBJ_ADDR.store(0, Ordering::Release);
        PLAY_OPT_HANDLE.store(0, Ordering::Release);
        CONSOLE_GROUP_HANDLE.store(0, Ordering::Release);
        LAST_STOCK_IDX.store(NO_INDEX, Ordering::Release);
        ACTIVE_EMU_IDX.store(NO_INDEX, Ordering::Release);
        PENDING_EMU_CARD.store(NO_INDEX, Ordering::Release);
    }

    if st.snapshot != prev {
        STATE_GEN.fetch_add(1, Ordering::Release);
    }
    let gen = STATE_GEN.load(Ordering::Acquire);
    if gen == st.last_published_gen {
        return None;
    }
    st.last_published_gen = gen;
    Some(st.snapshot.clone())
}

/// Polled from `on_tick` so detours never call back into VISE host locks.
pub fn take_notice() -> Option<String> {
    let lock = STATE.get()?;
    let mut st = lock.lock().ok()?;
    st.pending_notice.take()
}

unsafe extern "C" fn detour_set_uiapp_event_handler(uiapp_hash: u32, event_type: u32, handler_ptr: u64) {
    let orig_ptr = ORIG_SET_UIAPP_EVENT_HANDLER.load(Ordering::Acquire);
    if !orig_ptr.is_null() {
        let orig: SetUiappEventHandlerFn = std::mem::transmute(orig_ptr);
        orig(uiapp_hash, event_type, handler_ptr);
    }
    if !ACTIVE.load(Ordering::Acquire) || uiapp_hash != CONSOLE_UIAPP_HASH {
        return;
    }
    log_event_line(&format!("SET_UIAPP_EVENT_HANDLER uiapp={uiapp_hash:#010x} event_type={event_type} handler={handler_ptr:#x}"));
}

unsafe extern "C" fn detour_register_object(name_hash: u32, object_slot: *mut u64) {
    let pre_obj = crate::probe::read_u64(object_slot as u64).unwrap_or(0);
    let orig_ptr = ORIG_REGISTER_OBJECT.load(Ordering::Acquire);
    if !orig_ptr.is_null() {
        let orig: RegisterObjectFn = std::mem::transmute(orig_ptr);
        orig(name_hash, object_slot);
    }
    if !ACTIVE.load(Ordering::Acquire) || (name_hash != CONSOLE_OBJ_HASH && name_hash != CONSOLE_RT_OBJ_HASH) {
        return;
    }
    let obj_ptr = crate::probe::read_u64(object_slot as u64).unwrap_or(pre_obj);
    let klass = crate::probe::read_u64(obj_ptr).unwrap_or(0);
    let class_hash = crate::probe::read_u32(klass.wrapping_add(0x18)).unwrap_or(0);

    if name_hash == CONSOLE_OBJ_HASH && class_hash == CONSOLE_OBJ_CLASS_HASH {
        CONSOLE_OBJ_ADDR.store(obj_ptr, Ordering::Release);
        PLAY_OPT_HANDLE.store(0, Ordering::Release);
        CONSOLE_GROUP_HANDLE.store(0, Ordering::Release);
        LAST_STOCK_IDX.store(NO_INDEX, Ordering::Release);
        ACTIVE_EMU_IDX.store(NO_INDEX, Ordering::Release);
        PENDING_EMU_CARD.store(NO_INDEX, Ordering::Release);
        LOG_LINES_THIS_OPEN.store(0, Ordering::Release);
        log_event_line(&format!("REGISTER_OBJECT 0x40fb610f obj={obj_ptr:#x} klass={klass:#x}"));
    } else if name_hash == CONSOLE_RT_OBJ_HASH && class_hash == CONSOLE_RT_CLASS_HASH {
        CONSOLE_RT_OBJ_ADDR.store(obj_ptr, Ordering::Release);
        log_event_line(&format!("REGISTER_OBJECT 0x5c5fc365 rt_obj={obj_ptr:#x} klass={klass:#x}"));
    }
}

unsafe extern "C" fn detour_add_interaction_option(group_handle: u32, option_hash: u32) -> u32 {
    let orig_ptr = ORIG_ADD_INTERACTION_OPTION.load(Ordering::Acquire);
    let handle = if !orig_ptr.is_null() {
        let orig: AddInteractionOptionFn = std::mem::transmute(orig_ptr);
        orig(group_handle, option_hash)
    } else {
        0
    };
    if ACTIVE.load(Ordering::Acquire) && CONSOLE_OPT_HASHES.contains(&option_hash) {
        CONSOLE_GROUP_HANDLE.store(group_handle, Ordering::Release);
        if option_hash == CONSOLE_OPT_PLAY_HASH {
            PLAY_OPT_HANDLE.store(handle, Ordering::Release);
            STATE_GEN.fetch_add(1, Ordering::Release);
        }
        log_event_line(&format!(
            "ADD_INTERACTION_OPTION group={group_handle:#x} opt={option_hash:#010x} -> handle={handle:#x}"
        ));
    }
    handle
}

unsafe extern "C" fn detour_notify_field(field_ptr: u64) {
    let active = ACTIVE.load(Ordering::Acquire);
    let obj = CONSOLE_OBJ_ADDR.load(Ordering::Acquire);
    let rt = CONSOLE_RT_OBJ_ADDR.load(Ordering::Acquire);

    // Pre-notify interception on `0x40fb610f + 0x20`: step across the combined
    // 3-stock + N-emulator carousel and queue `on_tick` to upload the selected
    // emulator's pre-rendered dashboard into our 3-slot `TxdStore` ring buffer.
    if active && obj != 0 && field_ptr == obj.wrapping_add(OFF_OBJ_SELECTED_KEY) {
        let incoming_key = crate::probe::read_u64(field_ptr).unwrap_or(0);
        if let Some(in_idx) = STOCK_GAME_KEYS.iter().position(|&k| k == incoming_key) {
            let in_u32 = in_idx as u32;
            let prev_stock = LAST_STOCK_IDX.swap(in_u32, Ordering::AcqRel);
            let cur_emu = ACTIVE_EMU_IDX.load(Ordering::Acquire);
            let count = EMU_COUNT.load(Ordering::Acquire) as usize;
            let next_emu = step_carousel_idx(prev_stock, in_u32, cur_emu, count);
            ACTIVE_EMU_IDX.store(next_emu, Ordering::Release);
            if next_emu != NO_INDEX {
                PENDING_EMU_CARD.store(next_emu, Ordering::Release);
                let hold_key = TV_PLACEHOLDER_KEY.load(Ordering::Acquire);
                if hold_key != 0 {
                    std::ptr::write_volatile(field_ptr as *mut u64, hold_key);
                }
                STATE_GEN.fetch_add(1, Ordering::Release);
            } else if cur_emu != NO_INDEX {
                PENDING_EMU_CARD.store(NO_INDEX, Ordering::Release);
                STATE_GEN.fetch_add(1, Ordering::Release);
            }
        }
    }

    let orig_ptr = ORIG_NOTIFY_FIELD.load(Ordering::Acquire);
    if !orig_ptr.is_null() {
        let orig: NotifyFieldFn = std::mem::transmute(orig_ptr);
        orig(field_ptr);
    }
    if !active {
        return;
    }
    if rt != 0 && field_ptr == rt.wrapping_add(OFF_RT_ID) {
        let rt_id = crate::probe::read_u32(field_ptr).map(|v| v as i32).unwrap_or(-1);
        log_event_line(&format!("NOTIFY _renderTargetId={rt_id}"));
        return;
    }
    if obj != 0 && field_ptr >= obj && field_ptr < obj.saturating_add(0x50) {
        let off = field_ptr - obj;
        let val64 = crate::probe::read_u64(field_ptr).unwrap_or(0);
        log_event_line(&format!(
            "NOTIFY obj+{off:#x} ({}) val={val64:#018x}",
            field_name_for_offset(off)
        ));
        if off == OFF_OBJ_SELECTED_KEY {
            let games = read_stock_games(obj);
            if !games.is_empty() {
                if let Some(lock) = STATE.get() {
                    if let Ok(mut st) = lock.lock() {
                        st.snapshot.stock_games = games;
                    }
                }
            }
        }
    }
}

fn target_image_info(host: &HostApi) -> Option<(String, u64)> {
    let f = host.target_image?;
    let mut info = TargetImageInfo {
        size: std::mem::size_of::<TargetImageInfo>() as u32,
        coff_timestamp: 0,
        base_address: 0,
        image_size: 0,
        build: StrView { data: std::ptr::null(), len: 0 },
    };
    // SAFETY: `info` matches `vise_target_image_info_v1` layout.
    let st = unsafe { f(host.ctx, (&mut info as *mut TargetImageInfo).cast()) };
    if st != ffi::OK {
        return None;
    }
    // SAFETY: `build` is a borrowed view valid for the host session.
    let build = unsafe { info.build.as_str()?.to_owned() };
    Some((build, info.base_address))
}

fn has_hooks_capability(host: &HostApi) -> bool {
    let Some(f) = host.query_capability else { return false };
    let mut supported: i32 = 0;
    // SAFETY: `supported` is a valid i32 out-pointer.
    let st = unsafe { f(host.ctx, StrView::of("hooks"), &mut supported) };
    st == ffi::OK && supported != 0
}

unsafe fn register_one(
    h16: &ffi::HostApi16,
    rva: u64,
    detour: *mut c_void,
    orig_slot: &AtomicPtr<c_void>,
    expected: &[u8],
) -> Result<Handle, i32> {
    let Some(reg) = h16.register_hook else { return Err(ffi::ERR_ABI_MISMATCH) };
    let desc = HookDesc {
        size: std::mem::size_of::<HookDesc>() as u32,
        flags: 0,
        target_rva: rva,
        detour,
        original: orig_slot.as_ptr(),
        expected: expected.as_ptr(),
        expected_len: expected.len() as u32,
        reserved: 0,
    };
    let mut handle = Handle::default();
    let st = reg(h16.v14.ctx, &desc, &mut handle);
    if st == ffi::OK {
        Ok(handle)
    } else {
        Err(st)
    }
}

struct HookSpec {
    name: &'static str,
    rva: u64,
    detour: *mut c_void,
    slot: &'static AtomicPtr<c_void>,
    expected: &'static [u8],
}

/// Installs the live console bridge hooks when running on VISE ABI 1.6+
/// against the base title build `1.0.2.1`. Returns `(Option<InstalledHooks>, summary)`.
///
/// # Safety
/// `host` must be a valid `vise_host_api_v1` pointer from `vise_plugin_init`.
pub unsafe fn install(host: *const HostApi, vs5_root: &Path) -> (Option<InstalledHooks>, String) {
    let Some(h16) = ffi::as_v16(host) else {
        return (None, "console bridge skipped (VISE ABI < 1.6)".into());
    };
    if !has_hooks_capability(&h16.v14) {
        return (None, "console bridge skipped (no hooks capability)".into());
    }
    let (build, image_base) = target_image_info(&h16.v14).unwrap_or_default();
    if build != TARGET_BUILD || image_base == 0 {
        return (None, format!("console bridge skipped (build '{build}', expected '{TARGET_BUILD}')"));
    }

    let resolver_ok = crate::probe::matches_bytes(image_base.wrapping_add(RVA_BINDING_TABLE_REF), BYTES_BINDING_TABLE_REF)
        && crate::probe::matches_bytes(image_base.wrapping_add(RVA_RESOLVE_BINDING), BYTES_RESOLVE_BINDING);
    if resolver_ok {
        BINDING_REGISTRY_ADDR.store(image_base.wrapping_add(RVA_BINDING_TABLE), Ordering::Release);
        RESOLVE_BINDING_PTR.store(image_base.wrapping_add(RVA_RESOLVE_BINDING) as *mut c_void, Ordering::Release);
    }

    let _ = STATE.set(Mutex::new(BridgeState {
        traces_dir: vs5_root.join("traces"),
        snapshot: ConsoleSnapshot {
            open: false,
            render_target: -1,
            selected_key: 0,
            selected_index: None,
            active_emu_index: None,
            play_option_handle: 0,
            group_handle: 0,
            stock_games: Vec::new(),
        },
        last_fields: None,
        last_obj_addr: 0,
        last_published_gen: 0,
        pending_notice: None,
    }));
    ACTIVE.store(true, Ordering::Release);

    let specs = [
        HookSpec {
            name: "SET_UIAPP_EVENT_HANDLER",
            rva: RVA_SET_UIAPP_EVENT_HANDLER_IMPL,
            detour: detour_set_uiapp_event_handler as *mut c_void,
            slot: &ORIG_SET_UIAPP_EVENT_HANDLER,
            expected: PROLOGUE_SET_UIAPP_EVENT_HANDLER_IMPL,
        },
        HookSpec {
            name: "REGISTER_OBJECT",
            rva: RVA_REGISTER_OBJECT_IMPL,
            detour: detour_register_object as *mut c_void,
            slot: &ORIG_REGISTER_OBJECT,
            expected: PROLOGUE_REGISTER_OBJECT_IMPL,
        },
        HookSpec {
            name: "NOTIFY_FIELD_CHANGED",
            rva: RVA_NOTIFY_FIELD_IMPL,
            detour: detour_notify_field as *mut c_void,
            slot: &ORIG_NOTIFY_FIELD,
            expected: PROLOGUE_NOTIFY_FIELD_IMPL,
        },
        HookSpec {
            name: "ADD_INTERACTION_OPTION",
            rva: RVA_ADD_INTERACTION_OPTION_IMPL,
            detour: detour_add_interaction_option as *mut c_void,
            slot: &ORIG_ADD_INTERACTION_OPTION,
            expected: PROLOGUE_ADD_INTERACTION_OPTION_IMPL,
        },
    ];

    let mut handles = Vec::new();
    let mut notes = vec![format!("gc_resolver={}", if resolver_ok { "ok" } else { "mismatch" })];
    for spec in &specs {
        match register_one(h16, spec.rva, spec.detour, spec.slot, spec.expected) {
            Ok(h) => {
                handles.push(h);
                notes.push(format!("{}@0x{:x}=ok", spec.name, spec.rva));
            }
            Err(st) => {
                notes.push(format!("{}@0x{:x}=err({st})", spec.name, spec.rva));
            }
        }
    }

    let summary = format!("console bridge: {}", notes.join(", "));
    if handles.is_empty() {
        ACTIVE.store(false, Ordering::Release);
        (None, summary)
    } else {
        (Some(InstalledHooks { handles }), summary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selected_index_matches_stock_keys() {
        let games = vec![
            StockGame { index: 0, key: 0x608b_f472_bbeb_df5a, tag: 0x1d9d_c19c },
            StockGame { index: 1, key: 0x50b4_807a_c9c0_4456, tag: 0x16df_811c },
            StockGame { index: 2, key: 0x28fc_cff5_c16f_ee70, tag: 0xa232_ed09 },
        ];
        assert_eq!(find_selected_index(&games, 0x608b_f472_bbeb_df5a), Some(0));
        assert_eq!(find_selected_index(&games, 0x28fc_cff5_c16f_ee70), Some(2));
        assert_eq!(find_selected_index(&games, 0), None);
        assert_eq!(find_selected_index(&games, 0x1234), None);
    }

    #[test]
    fn field_names_cover_known_offsets() {
        assert_eq!(field_name_for_offset(0x20), "0x31d13f0d(selected_key)");
        assert_eq!(field_name_for_offset(0x48), "0xaab99e01(u32)");
        assert_eq!(field_name_for_offset(0x99), "unknown");
    }

    #[test]
    fn binding_hash_mixer_is_deterministic() {
        assert_eq!(mix_binding_hash(0), 0);
        assert_ne!(mix_binding_hash(CONSOLE_OBJ_HASH), CONSOLE_OBJ_HASH);
        assert_ne!(mix_binding_hash(CONSOLE_OBJ_HASH), mix_binding_hash(CONSOLE_RT_OBJ_HASH));
    }

    #[test]
    fn field_diff_reports_only_changed_fields() {
        let a = ConsoleFields::default();
        let mut b = a;
        b.f20_selected_key = 0x50b4_807a_c9c0_4456;
        b.f30_u8[1] = 1;
        b.f34_u32[2] = 0xdead_beef;
        let diff = format_field_diff(a, b);
        assert!(diff.contains("+0x20(0x31d13f0d)=0x50b4807ac9c04456"));
        assert!(diff.contains("+0x31(0x37c85c49)=1"));
        assert!(diff.contains("+0x3c(0x61fd1887)=0xdeadbeef"));
        assert!(!diff.contains("+0x28"));
    }

    #[test]
    fn carousel_steps_seamlessly_across_stock_and_emulators() {
        let keys = [0x1111u64, 0x2222, 0x3333];
        // Normal stock navigation stays on stock games
        assert_eq!(step_carousel(0, 1, NO_INDEX, &keys), (NO_INDEX, None));
        assert_eq!(step_carousel(1, 2, NO_INDEX, &keys), (NO_INDEX, None));
        // Pressing Next past stock 2 enters emulator 0
        assert_eq!(step_carousel(2, 0, NO_INDEX, &keys), (0, Some(0x1111)));
        // Pressing Next inside emulators advances 0 -> 1 -> 2 -> exit to stock
        assert_eq!(step_carousel(0, 1, 0, &keys), (1, Some(0x2222)));
        assert_eq!(step_carousel(1, 2, 1, &keys), (2, Some(0x3333)));
        assert_eq!(step_carousel(2, 0, 2, &keys), (NO_INDEX, None));
        // Pressing Prev past stock 0 enters last emulator (2)
        assert_eq!(step_carousel(0, 2, NO_INDEX, &keys), (2, Some(0x3333)));
        assert_eq!(step_carousel(2, 1, 2, &keys), (1, Some(0x2222)));
        assert_eq!(step_carousel(1, 0, 1, &keys), (0, Some(0x1111)));
        assert_eq!(step_carousel(0, 2, 0, &keys), (NO_INDEX, None));
    }
}
