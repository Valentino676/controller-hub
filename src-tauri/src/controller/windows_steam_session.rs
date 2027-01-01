//! Read-only correlation of configured running games with the current Windows process tree.
use std::collections::HashMap;
use std::ffi::c_void;

const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
const MAX_PROCESSES: usize = 32_768;
const MAX_PARENT_DEPTH: usize = 12;
const MAX_PATH: usize = 260;

#[repr(C)]
struct ProcessEntry32W {
    size: u32,
    usage: u32,
    process_id: u32,
    default_heap_id: usize,
    module_id: u32,
    threads: u32,
    parent_process_id: u32,
    base_priority: i32,
    flags: u32,
    executable: [u16; MAX_PATH],
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> *mut c_void;
    fn Process32FirstW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(snapshot: *mut c_void, entry: *mut ProcessEntry32W) -> i32;
    fn CloseHandle(handle: *mut c_void) -> i32;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SteamLaunchObservation {
    pub executable: String,
    pub steam_parent_chain: bool,
    pub evidence: String,
    pub confidence: String,
}

#[derive(Clone)]
struct ProcessRow {
    parent_pid: u32,
    executable: String,
}

fn snapshot_process_tree() -> Result<HashMap<u32, ProcessRow>, String> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot as isize == -1 {
        return Err(std::io::Error::last_os_error().to_string());
    }

    let mut entry = ProcessEntry32W {
        size: std::mem::size_of::<ProcessEntry32W>() as u32,
        usage: 0,
        process_id: 0,
        default_heap_id: 0,
        module_id: 0,
        threads: 0,
        parent_process_id: 0,
        base_priority: 0,
        flags: 0,
        executable: [0; MAX_PATH],
    };
    let mut rows = HashMap::new();
    let mut ok = unsafe { Process32FirstW(snapshot, &mut entry) } != 0;
    while ok {
        if rows.len() >= MAX_PROCESSES {
            unsafe { CloseHandle(snapshot); }
            return Err("Windows-Prozessinventar überschreitet das Sicherheitslimit.".into());
        }
        let end = entry.executable.iter().position(|unit| *unit == 0).unwrap_or(MAX_PATH);
        let executable = String::from_utf16_lossy(&entry.executable[..end]);
        if entry.process_id != 0 && !executable.is_empty() {
            rows.insert(entry.process_id, ProcessRow {
                parent_pid: entry.parent_process_id,
                executable,
            });
        }
        ok = unsafe { Process32NextW(snapshot, &mut entry) } != 0;
    }
    let error = std::io::Error::last_os_error();
    unsafe { CloseHandle(snapshot); }
    if error.raw_os_error() != Some(18) {
        return Err(format!("Windows-Prozessbaum konnte nicht vollständig gelesen werden: {error}"));
    }
    Ok(rows)
}

fn launched_from_steam(pid: u32, rows: &HashMap<u32, ProcessRow>) -> bool {
    let mut current = pid;
    let mut visited = std::collections::HashSet::new();
    for _ in 0..MAX_PARENT_DEPTH {
        if !visited.insert(current) {
            return false;
        }
        let Some(row) = rows.get(&current) else { return false; };
        if row.executable.eq_ignore_ascii_case("steam.exe") {
            return true;
        }
        if row.parent_pid == 0 || row.parent_pid == current {
            return false;
        }
        current = row.parent_pid;
    }
    false
}

pub fn scan_steam_launches(tracked_executables: &[String]) -> Result<Vec<SteamLaunchObservation>, String> {
    let rows = snapshot_process_tree()?;
    let mut observations = rows.iter().filter_map(|(pid, row)| {
        let tracked = tracked_executables.iter().any(|pattern| {
            crate::games::profile::executable_matches(pattern, &row.executable)
        });
        if !tracked {
            return None;
        }
        let steam_parent_chain = launched_from_steam(*pid, &rows);
        Some(SteamLaunchObservation {
            executable: row.executable.clone(),
            steam_parent_chain,
            evidence: if steam_parent_chain {
                "Die aktuelle Windows-Prozesskette führt über einen Vorfahren zu steam.exe.".into()
            } else {
                "Kein Steam-Prozess als Vorfahr in der aktuellen Windows-Prozessaufnahme nachweisbar.".into()
            },
            confidence: if steam_parent_chain {
                "Steam-Startpfad erkannt; Steam-Input-Aktivierung und Controller-Zuordnung bleiben unbestätigt.".into()
            } else {
                "Steam-Start nicht nachgewiesen; ein später gestarteter oder abgekoppelter Prozess ist möglich.".into()
            },
        })
    }).collect::<Vec<_>>();
    observations.sort_by(|a, b| a.executable.to_ascii_lowercase().cmp(&b.executable.to_ascii_lowercase()));
    observations.dedup_by(|a, b| a.executable.eq_ignore_ascii_case(&b.executable));
    Ok(observations)
}

#[cfg(test)]
mod tests {
    use super::{launched_from_steam, ProcessRow};
    use std::collections::HashMap;

    #[test]
    fn recognizes_steam_in_ancestor_chain_not_only_as_direct_parent() {
        let rows = HashMap::from([
            (10, ProcessRow { parent_pid: 1, executable: "steam.exe".into() }),
            (20, ProcessRow { parent_pid: 10, executable: "launcher.exe".into() }),
            (30, ProcessRow { parent_pid: 20, executable: "game.exe".into() }),
        ]);
        assert!(launched_from_steam(30, &rows));
    }

    #[test]
    fn unrelated_process_tree_is_not_attributed_to_steam() {
        let rows = HashMap::from([
            (10, ProcessRow { parent_pid: 1, executable: "explorer.exe".into() }),
            (30, ProcessRow { parent_pid: 10, executable: "game.exe".into() }),
        ]);
        assert!(!launched_from_steam(30, &rows));
    }

    #[test]
    fn parent_cycles_fail_closed() {
        let rows = HashMap::from([
            (10, ProcessRow { parent_pid: 20, executable: "one.exe".into() }),
            (20, ProcessRow { parent_pid: 10, executable: "two.exe".into() }),
        ]);
        assert!(!launched_from_steam(10, &rows));
    }
}
