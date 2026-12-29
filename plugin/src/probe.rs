//! A development aid beside [`crate::trace`]: on F6, the memory behind the
//! UI calls the tracer saw (data-binding objects and types, UI apps, texts,
//! texture requests), so the console dashboard's layout can be read off-line.
//!
//! Every read goes through `ReadProcessMemory` on this process, which fails
//! on an unreadable page instead of faulting: nothing here can crash the
//! game. Pointers found inside a block are followed two levels deep.

use std::{
    collections::{HashSet, VecDeque},
    fmt::Write as _,
    path::Path,
};

/// `vise_native_trace_event_v1`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Event {
    pub seq: u64,
    pub timestamp_us: u64,
    pub hash: u64,
    pub source: u32,
    pub arg_count: u32,
    pub args: [u64; 4],
    pub result: u64,
    pub is_unnamed: u32,
    pub name: [u8; 96],
}

/// Natives whose arguments and results point at UI memory worth keeping.
pub fn interesting(name: &str) -> bool {
    [
        "DATABINDING::",
        "UIAPPS::",
        "UIEVENTS::",
        "HUD::_CREATE_LOCALIZED_TEXT",
        "HUD::_UI",
        "PLAYER::_SET_PLAYER_ACTION_PROMPT_LABEL_TEXT",
        "TXD::_REQUEST_TEXTURE_DICTS_ASYNC",
        "BUILTIN::_GET_TYPE_HANDLE",
        "SCRIPT::_SERIALIZE_SCRIPT_OBJECT",
    ]
    .iter()
    .any(|p| name.starts_with(p))
}

fn is_secondary(name: &str) -> bool {
    name.starts_with("TXD::")
}

const BLOCK: usize = 0x200;
const FIRST_BLOCK: usize = 0x800;
const MAX_BLOCKS: usize = 4000;
const MAX_BLOCKS_PRIMARY_CALL: usize = 80;
const MAX_BLOCKS_SECONDARY_CALL: usize = 16;

/// A user-mode address that could be a pointer.
fn plausible(v: u64, align: u64) -> bool {
    (0x1_0000..0x7FFF_FFFF_0000).contains(&v) && v.is_multiple_of(align)
}

fn read(addr: u64, len: usize) -> Option<Vec<u8>> {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::{Diagnostics::Debug::ReadProcessMemory, Threading::GetCurrentProcess};
        let mut buf = vec![0u8; len];
        let mut got = 0usize;
        let ok = ReadProcessMemory(GetCurrentProcess(), addr as *const _, buf.as_mut_ptr().cast(), len, &mut got);
        if ok == 0 && got == 0 {
            // Partly readable: try the first page's worth.
            let first = (0x1000 - (addr as usize & 0xFFF)).min(len);
            if first < len {
                return read(addr, first);
            }
            return None;
        }
        buf.truncate(if ok != 0 { len } else { got });
        Some(buf)
    }
    #[cfg(not(windows))]
    {
        let _ = (addr, len);
        None
    }
}

/// Reads a single `u64` safely via `ReadProcessMemory`.
pub fn read_u64(addr: u64) -> Option<u64> {
    if !plausible(addr, 1) {
        return None;
    }
    let bytes = read(addr, 8)?;
    if bytes.len() < 8 {
        return None;
    }
    Some(u64::from_le_bytes(bytes[..8].try_into().ok()?))
}

/// Reads a single `u32` safely via `ReadProcessMemory`.
pub fn read_u32(addr: u64) -> Option<u32> {
    if !plausible(addr, 1) {
        return None;
    }
    let bytes = read(addr, 4)?;
    if bytes.len() < 4 {
        return None;
    }
    Some(u32::from_le_bytes(bytes[..4].try_into().ok()?))
}

/// Reads a single `u8` safely via `ReadProcessMemory`.
pub fn read_u8(addr: u64) -> Option<u8> {
    if !plausible(addr, 1) {
        return None;
    }
    let bytes = read(addr, 1)?;
    bytes.first().copied()
}

/// Verifies that `addr` starts with `expected` bytes via `ReadProcessMemory`.
pub fn matches_bytes(addr: u64, expected: &[u8]) -> bool {
    if !plausible(addr, 1) {
        return false;
    }
    let Some(bytes) = read(addr, expected.len()) else { return false };
    bytes.as_slice() == expected
}

/// Dumps a set of live root pointers (BFS, up to depth 2) into a formatted
/// hex/ASCII string using `ReadProcessMemory`. Safe to call from a hook.
#[allow(dead_code)]
pub fn dump_roots_to_string(label: &str, roots: &[u64], max_blocks: usize) -> (String, usize) {
    let mut out = String::new();
    let mut seen = HashSet::new();
    let mut queue: VecDeque<(u64, usize, u32)> = VecDeque::new();
    for &v in roots {
        if plausible(v, 4) {
            queue.push_back((v, FIRST_BLOCK, 0));
        }
    }
    let mut blocks = 0;
    while let Some((addr, len, depth)) = queue.pop_front() {
        if blocks >= max_blocks {
            break;
        }
        if !seen.insert(addr) {
            continue;
        }
        let Some(mem) = read(addr, len) else { continue };
        blocks += 1;
        let _ = writeln!(out, "@{addr:#x} depth={depth} len={:#x} from={label}", mem.len());
        for (i, row) in mem.chunks(16).enumerate() {
            let hex: Vec<String> = row.iter().map(|b| format!("{b:02x}")).collect();
            let text: String = row.iter().map(|&b| if (0x20..0x7f).contains(&b) { b as char } else { '.' }).collect();
            let _ = writeln!(out, "  +{:04x} {} |{}|", i * 16, hex.join(" "), text);
        }
        if depth < 2 {
            let (words, _) = mem.as_chunks::<8>();
            for w in words {
                let v = u64::from_le_bytes(*w);
                if plausible(v, 8) && !seen.contains(&v) {
                    queue.push_back((v, BLOCK, depth + 1));
                }
            }
        }
    }
    (out, blocks)
}

/// Writes the calls and the memory behind them to `file` (text: one call a
/// line, then `@address` and hex rows for every block read). Uses BFS with a
/// per-call block budget and probes non-TXD UI calls before TXD calls so a
/// large texture dictionary cannot starve DATABINDING/UIAPPS dumps.
pub fn dump(calls: &[(String, u32, [u64; 4], u64)], file: &Path) -> (usize, usize) {
    let mut out = String::new();
    let mut seen = HashSet::new();
    let mut ordered: Vec<&(String, u32, [u64; 4], u64)> = calls.iter().filter(|c| !is_secondary(&c.0)).collect();
    ordered.extend(calls.iter().filter(|c| is_secondary(&c.0)));

    for (name, argc, args, result) in calls {
        let _ = writeln!(out, "call {name} args={:x?} result={result:#x}", &args[..(*argc as usize).min(4)]);
    }

    let mut total_blocks = 0;
    let mut total_bytes = 0;
    for (name, argc, args, result) in ordered {
        if total_blocks >= MAX_BLOCKS {
            break;
        }
        let budget = if is_secondary(name) { MAX_BLOCKS_SECONDARY_CALL } else { MAX_BLOCKS_PRIMARY_CALL };
        let mut call_blocks = 0;
        let mut queue: VecDeque<(u64, usize, u32)> = VecDeque::new();
        for &v in args.iter().take((*argc as usize).min(4)).chain(std::iter::once(result)) {
            if plausible(v, 4) {
                queue.push_back((v, FIRST_BLOCK, 0));
            }
        }
        while let Some((addr, len, depth)) = queue.pop_front() {
            if total_blocks >= MAX_BLOCKS || call_blocks >= budget {
                break;
            }
            if !seen.insert(addr) {
                continue;
            }
            let Some(mem) = read(addr, len) else { continue };
            total_blocks += 1;
            call_blocks += 1;
            total_bytes += mem.len();
            let _ = writeln!(out, "@{addr:#x} depth={depth} len={:#x} from={name}", mem.len());
            for (i, row) in mem.chunks(16).enumerate() {
                let hex: Vec<String> = row.iter().map(|b| format!("{b:02x}")).collect();
                let text: String = row.iter().map(|&b| if (0x20..0x7f).contains(&b) { b as char } else { '.' }).collect();
                let _ = writeln!(out, "  +{:04x} {} |{}|", i * 16, hex.join(" "), text);
            }
            if depth < 2 {
                let (words, _) = mem.as_chunks::<8>();
                for w in words {
                    let v = u64::from_le_bytes(*w);
                    if plausible(v, 8) && !seen.contains(&v) {
                        queue.push_back((v, BLOCK, depth + 1));
                    }
                }
            }
        }
    }
    let _ = std::fs::write(file, out);
    (total_blocks, total_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_and_filters() {
        assert_eq!(std::mem::size_of::<Event>(), 176);
        assert!(interesting("DATABINDING::_REGISTER_OBJECT") && !interesting("PLAYER::PLAYER_PED_ID"));
        assert!(interesting("BUILTIN::_GET_TYPE_HANDLE") && interesting("SCRIPT::_SERIALIZE_SCRIPT_OBJECT"));
        assert!(plausible(0x2_63c3_01a8, 8) && !plausible(0x5c5f_c365 + 1, 8) && !plausible(0, 4));
        assert!(plausible(0x2_63c3_01a4, 4) && !plausible(0x2_63c3_01a4, 8));
    }
}
