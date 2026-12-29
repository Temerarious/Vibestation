//! A development aid: VISE's native-call tracer (`vise_core_get_native_tracer_bridge`;
//! vise.ini needs a `[tracer]` section, best with `enabled = false` so the
//! game runs at full speed until F5) started, saved and stopped on the
//! player's word, so a trace does not depend on VISE shutting down cleanly
//! (a game ended by the runner never reaches VISE's shutdown dump).

use std::{ffi::c_void, path::Path};

/// `vise_native_tracer_api_v1` (VISE v0.6.2, `core/include/vise/native_tracer.hpp`).
#[repr(C)]
pub struct TracerApi {
    pub size: u32,
    pub version: u32,
    pub ctx: *mut c_void,
    pub is_enabled: Option<unsafe extern "C" fn(*mut c_void) -> u32>,
    pub set_enabled: Option<unsafe extern "C" fn(*mut c_void, u32)>,
    pub set_flags: Option<unsafe extern "C" fn(*mut c_void, u32, u32, u32, u32)>,
    pub add_allow: Option<unsafe extern "C" fn(*mut c_void, u64) -> i32>,
    pub add_block: Option<unsafe extern "C" fn(*mut c_void, u64) -> i32>,
    pub clear_filters: Option<unsafe extern "C" fn(*mut c_void)>,
    pub clear_records: Option<unsafe extern "C" fn(*mut c_void)>,
    pub stats: Option<unsafe extern "C" fn(*mut c_void, *mut Stats)>,
    pub snapshot_recent: Option<unsafe extern "C" fn(*mut c_void, *mut c_void, u32) -> u32>,
    pub snapshot_summary: Option<unsafe extern "C" fn(*mut c_void, *mut c_void, u32) -> u32>,
    pub dump_to_file: Option<unsafe extern "C" fn(*mut c_void, *const i8, u32) -> i32>,
    pub record_event: Option<unsafe extern "C" fn(*mut c_void, *const c_void)>,
}

#[repr(C)]
#[derive(Default, Debug)]
pub struct Stats {
    pub total_hits: u64,
    pub unique_hashes: u64,
    pub recorded_events: u64,
    pub retained_events: u64,
    pub enabled: u32,
    pub game_hook_active: u32,
}

const JSONL: u32 = 1;

/// High-frequency per-frame polling natives observed in console traces that
/// otherwise evict setup UI calls from VISE's 4,096-event ring buffer.
const SPAM_BLOCKS: &[u64] = &[
    0x5e0bcbeb228df00b, // MISC::_QUATERNION_FROM_EULER
    0xae4d2a87e110b846, // MISC::_QUATERNION_NLERP_NEAR
    0x41bd4e31917c5aef, // MISC::_VECTOR_LERP
    0x6471f11ff69d8a77, // PLAYER::PLAYER_PED_ID
    0x030eff3e882056a7, // MISC::GET_FRAME_COUNT
    0x433592d1fac6828f, // ANIMSCRIPT::_ANIMSCRIPT_APPLY_ENTITY_ANIM_PARAM
    0x6c660bb25792a0f9, // ENTITY::GET_ENTITY_COORDS
    0xd1f0e9882bd42914, // ENTITY::DOES_ENTITY_EXIST
    0x7640533b8abf1655, // MISC::_QUATERNION_LOOK_AT_UP_FROM_QUATERNION
    0x1cf8044161b109ea, // SCRIPT::IS_THREAD_EXIT_REQUESTED
    0xf05489edd8a5d1d3, // ITEMSETS::GET_INDEXED_ITEM_IN_ITEMSET
    0x6bb683fc651cce47, // PLAYER::_GET_PLAYER_CHARACTER_HASH
    0x4fe6bb85fea33ed6, // MISC::_SET_UNAVAILABLE_CONTENT_LOCATION
    0x20d007b80ab8d37f, // CAMERA::IS_SCREEN_FADED_OUT
    0x4449261fc4102397, // MISC::_VECTOR_DISTANCE
    0xe5d157829f6b52fe, // PED::GET_VEHICLE_PED_IS_USING
    0xe3c343f66ded7d96, // MISC::_QUATERNION_MULTIPLY
    0x2dfe46c8d8a0daa1, // PLAYER::GET_PLAYER_PED
    0x74b68d0a64c21eb3, // MISC::_TRANSFORM_POINT_INVERSE
    0xef69383f9a5f5fec, // MISC::_QUATERNION_ROTATE_VECTOR
    0x25ff7c675a285834, // MISC::_VECTOR_NORMALIZE
    0x26a8372bb81c7a4f, // PLAYER::GET_PLAYER_INDEX
    0xe2da35f466854298, // PED::IS_PED_IN_ANY_VEHICLE
    0xad6886e212df34e0, // STREAMING::IS_PLAYER_SWITCH_IN_PROGRESS
    0xdddb538e4c474272, // PLAYER::_GET_PLAYER_CHARACTER_SWAP_ACTIVE
    0x5729033625eda6f2, // ANIMSCENE::_IS_CUTSCENE_PLAYING
    0xcff4391aeed220a9, // PERSCHAR::_QUERY_PERSCHAR_INDEX_FROM_HASH
    0xabf30063c8c9f685, // MISC::_VECTOR_DOT
    0xc8a929793818f6bf, // MISC::_QUATERNION_INVERSE_ROTATE_VECTOR
    0x026ae368712401da, // CAMERA::_GET_CAMERA_AIM_ZOOM_BLEND
    0xb4913ded09cecb3a, // CAMERA::IS_FIRST_PERSON_AIM_CAM_ACTIVE
    0xd619914e19aa62dd, // PLAYER::_GET_PARTNER_PLAYER_CHARACTER_HASH
    0x2e7315027b8aad03, // PED::_IS_PED_ACTIVE
    0x8d7fc24751107432, // MISC::_RELEASE_OUTFIT_COLLECTION
    0xf3c87e2f9f2ff6b1, // MISC::_REQUEST_OUTFIT_COLLECTION
    0xd0d3fdb70a5fee95, // MISC::_CONDITION_IS_ACTIVE
    0x53da6ddbc0dadaa4, // MISC::_QUATERNION_BETWEEN_VECTORS
    0x817c8283c31c04e9, // SCRIPT::SCRIPT_THREAD_ITERATOR_GET_NEXT_THREAD_ID
    0x6def2c9a2589560c, // ENTITY::GET_ENTITY_MODEL
    0x18afb44582a4e077, // ENTITY::IS_ENTITY_DEAD
    0x582c0998b0981713, // MISC::GET_GAME_TIMER
    0xca4d7c2f8db34762, // SCRIPT::GET_NAME_OF_SCRIPT_WITH_THIS_ID
    0x6c00d67ecab9054d, // ENTITY::WOULD_ENTITY_BE_OCCLUDED
    0x7b9ba9dbebfe7717, // ENTITY::IS_ENTITY_OCCLUDED
    0x3d4e6e6637d30df7, // CLOCK::GET_CLOCK_HOURS
    0x47dc2440b1e9ddce, // CLOCK::GET_CLOCK_MINUTES
    0x9d4a0f7f49efe541, // CLOCK::GET_CLOCK_SECONDS
    0xb228f1a9a107367f, // MISC::_QUATERNION_TO_EULER
    0xf863094301664992, // PAD::DISABLE_CONTROL_ACTION
];

/// A call worth probing: name, argument count, arguments, result.
type Call = (String, u32, [u64; 4], u64);

fn push_unique(calls: &mut Vec<Call>, entry: Call) {
    if !calls.contains(&entry) {
        calls.push(entry);
    }
}

/// The UI calls in the event ring (every distinct invocation, oldest first).
fn recent_calls(a: &TracerApi, calls: &mut Vec<Call>) {
    let Some(f) = a.snapshot_recent else { return };
    let mut ring = vec![std::mem::MaybeUninit::<crate::probe::Event>::zeroed(); 8192];
    // SAFETY: room for `ring.len()` events, as the tracer is told.
    let n = (unsafe { f(a.ctx, ring.as_mut_ptr().cast(), ring.len() as u32) } as usize).min(ring.len());
    for e in &ring[..n] {
        // SAFETY: the tracer filled the first `n`; zeroed is valid for the rest.
        let e = unsafe { e.assume_init() };
        let end = e.name.iter().position(|&b| b == 0).unwrap_or(e.name.len());
        let name = String::from_utf8_lossy(&e.name[..end]);
        if crate::probe::interesting(&name) {
            push_unique(calls, (name.to_string(), e.arg_count, e.args, e.result));
        }
    }
}

/// `vise_native_trace_summary_v1`: one native, every call since the clear.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Summary {
    pub hash: u64,
    pub hit_count: u64,
    pub arg_count: u32,
    pub is_unnamed: u32,
    pub last_args: [u64; 4],
    pub last_result: u64,
    pub name: [u8; 96],
}

/// Every native called since [`clear`], most called first, as JSON Lines
/// beside the events: the event ring keeps only the last few seconds.
fn write_summary(a: &TracerApi, file: &Path, calls: &mut Vec<Call>) -> usize {
    let Some(f) = a.snapshot_summary else { return 0 };
    let mut rows = vec![Summary { hash: 0, hit_count: 0, arg_count: 0, is_unnamed: 0, last_args: [0; 4], last_result: 0, name: [0; 96] }; 16384];
    // SAFETY: room for `rows.len()` summaries, as the tracer is told.
    let n = unsafe { f(a.ctx, rows.as_mut_ptr().cast(), rows.len() as u32) } as usize;
    let n = n.min(rows.len());
    let mut text = String::new();
    for r in &rows[..n] {
        let end = r.name.iter().position(|&b| b == 0).unwrap_or(r.name.len());
        let name = String::from_utf8_lossy(&r.name[..end]);
        if crate::probe::interesting(&name) {
            push_unique(calls, (name.to_string(), r.arg_count, r.last_args, r.last_result));
        }
        let args: Vec<String> = r.last_args.iter().map(|v| format!("\"{v:#018x}\"")).collect();
        text.push_str(&format!(
            "{{\"hash\":\"{:#018x}\",\"name\":\"{}\",\"hits\":{},\"arg_count\":{},\"last_args\":[{}],\"last_result\":\"{:#018x}\"}}\n",
            r.hash,
            name.replace('\\', "\\\\").replace('"', "\\\""),
            r.hit_count,
            r.arg_count,
            args.join(","),
            r.last_result
        ));
    }
    let _ = std::fs::write(file, text);
    n
}

fn api() -> Option<TracerApi> {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
        let module = GetModuleHandleA(c"vise_core.dll".as_ptr().cast());
        if module.is_null() {
            return None;
        }
        let f = GetProcAddress(module, c"vise_core_get_native_tracer_bridge".as_ptr().cast())?;
        let get: unsafe extern "C" fn(*mut c_void, u32) -> i32 = std::mem::transmute(f);
        let mut a: TracerApi = std::mem::zeroed();
        if get((&mut a as *mut TracerApi).cast(), std::mem::size_of::<TracerApi>() as u32) == 0 || a.version != 1 {
            return None;
        }
        Some(a)
    }
    #[cfg(not(windows))]
    None
}

fn stats(a: &TracerApi) -> Stats {
    let mut s = Stats::default();
    if let Some(f) = a.stats {
        // SAFETY: the tracer's own function and context.
        unsafe { f(a.ctx, &mut s) };
    }
    s
}

/// Starts a clean trace: past records gone, high-frequency math/world spam
/// blocked, game and mod calls, named and unnamed.
pub fn clear() -> String {
    let Some(a) = api() else { return "the VISE tracer is not available".into() };
    // SAFETY: the tracer's own functions and context.
    unsafe {
        if let Some(f) = a.clear_filters {
            f(a.ctx);
        }
        if let Some(f) = a.add_block {
            for &hash in SPAM_BLOCKS {
                f(a.ctx, hash);
            }
        }
        if let Some(f) = a.set_flags {
            f(a.ctx, 0, 1, 1, 0);
        }
        if let Some(f) = a.clear_records {
            f(a.ctx);
        }
        if let Some(f) = a.set_enabled {
            f(a.ctx, 1);
        }
    }
    let s = stats(&a);
    if s.game_hook_active == 0 {
        return "trace started, but VISE could not hook the game's calls (is there a [tracer] section in vise.ini?)".into();
    }
    "trace started".into()
}

/// Saves what the tracer holds to `file` (JSON Lines).
pub fn dump(file: &Path) -> String {
    let Some(a) = api() else { return "the VISE tracer is not available".into() };
    // Tracing slows every native call: pause before reading/dumping so nothing
    // new shifts the ring mid-capture.
    if let Some(f) = a.set_enabled {
        // SAFETY: the tracer's own function and context.
        unsafe { f(a.ctx, 0) };
    }
    let s = stats(&a);
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let Ok(path) = std::ffi::CString::new(file.to_string_lossy().as_bytes()) else { return "bad path".into() };
    // SAFETY: as above; the path lives for the call.
    let r = unsafe { a.dump_to_file.map(|f| f(a.ctx, path.as_ptr(), JSONL)).unwrap_or(-1) };
    let mut calls = Vec::new();
    recent_calls(&a, &mut calls);
    let natives = write_summary(&a, &file.with_extension("summary.jsonl"), &mut calls);
    let (blocks, _) = crate::probe::dump(&calls, &file.with_extension("memory.txt"));
    if let Some(f) = a.clear_filters {
        // SAFETY: the tracer's own function and context.
        unsafe { f(a.ctx) };
    }
    if r == 0 {
        format!(
            "trace saved: {} calls of {} natives ({natives} in the summary, {} UI calls, {blocks} memory blocks) to {}",
            s.total_hits,
            s.unique_hashes,
            calls.len(),
            file.display()
        )
    } else {
        format!("trace not saved (VISE said {r})")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{offset_of, size_of};

    #[test]
    fn layouts_match_vise() {
        assert_eq!(offset_of!(TracerApi, ctx), 8);
        assert_eq!(offset_of!(TracerApi, dump_to_file), 16 + 10 * 8);
        assert_eq!(size_of::<TracerApi>(), 16 + 12 * 8);
        assert_eq!(size_of::<Stats>(), 40);
        assert_eq!(size_of::<Summary>(), 160);
    }
}
